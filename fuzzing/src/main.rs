mod generator;
mod report;
mod rng;
mod runner;

use std::{
    env,
    fs,
    io,
    path::PathBuf,
    process,
    slice,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use generator::gen_test_case;
use report::{format_discrepancies, print_progress, print_summary, save_case};
use rng::Rng;
use runner::{RunConfig, compare, run_test_case};

// ---------------------------------------------------------------------------
// Defaults
// ---------------------------------------------------------------------------

const DEFAULT_ITERATIONS: u64 = 10_000;
const DEFAULT_ORIGINAL_BINARY: &str = "/usr/sbin/anacron";
const DEFAULT_OUTPUT_DIR: &str = "./fuzzing-output";
const DEFAULT_RUST_BINARY: &str = "/usr/local/bin/anacron-rs";
const DEFAULT_TIMEOUT_SECS: u64 = 30;

// ---------------------------------------------------------------------------
// CLI configuration
// ---------------------------------------------------------------------------

/// Runtime configuration parsed from command-line arguments.
struct Config {
    /// Number of fuzzing iterations to run.
    iterations: u64,
    /// Path to the original anacron binary.
    original_bin: String,
    /// Output directory where failing cases are saved.
    output_dir: PathBuf,
    /// Path to the anacron-rs binary.
    rust_bin: String,
    /// PRNG seed.
    seed: u64,
    /// Per-process wall-clock timeout.
    timeout: Duration,
}

impl Config {
    /// Parses `argv` and returns a `Config`, or an error message.
    fn from_args(args: &[String]) -> Result<Self, String> {
        let mut iterations = DEFAULT_ITERATIONS;
        let mut original_bin = String::from(DEFAULT_ORIGINAL_BINARY);
        let mut output_dir = PathBuf::from(DEFAULT_OUTPUT_DIR);
        let mut rust_bin = String::from(DEFAULT_RUST_BINARY);
        let mut seed: Option<u64> = None;
        let mut timeout_secs = DEFAULT_TIMEOUT_SECS;

        let mut idx = 0_usize;
        while idx < args.len() {
            let arg = match args.get(idx) {
                Some(val) => val.as_str(),
                None => break,
            };
            match arg {
                "--help" | "-h" => {
                    print_usage();
                    return Err(String::new()); // signals "exit 0"
                }
                "--iterations" => {
                    idx = idx.saturating_add(1);
                    let val = args.get(idx).ok_or("--iterations requires a value")?;
                    iterations = val.parse::<u64>().map_err(|_| "--iterations: not a number")?;
                }
                "--original" => {
                    idx = idx.saturating_add(1);
                    original_bin
                        .clone_from(args.get(idx).ok_or("--original requires a value")?);
                }
                "--output" => {
                    idx = idx.saturating_add(1);
                    output_dir = PathBuf::from(
                        args.get(idx).ok_or("--output requires a value")?,
                    );
                }
                "--rust" => {
                    idx = idx.saturating_add(1);
                    rust_bin.clone_from(args.get(idx).ok_or("--rust requires a value")?);
                }
                "--seed" => {
                    idx = idx.saturating_add(1);
                    let val = args.get(idx).ok_or("--seed requires a value")?;
                    seed = Some(val.parse::<u64>().map_err(|_| "--seed: not a number")?);
                }
                "--timeout" => {
                    idx = idx.saturating_add(1);
                    let val = args.get(idx).ok_or("--timeout requires a value")?;
                    timeout_secs =
                        val.parse::<u64>().map_err(|_| "--timeout: not a number")?;
                }
                other => return Err(format!("Unknown argument: {other}")),
            }
            idx = idx.saturating_add(1);
        }

        let actual_seed = seed.unwrap_or_else(default_seed);

        Ok(Self {
            iterations,
            original_bin,
            output_dir,
            rust_bin,
            seed: actual_seed,
            timeout: Duration::from_secs(timeout_secs),
        })
    }
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

fn main() {
    let raw_args: Vec<String> = env::args().skip(1).collect();
    let config = match Config::from_args(&raw_args) {
        Ok(cfg) => cfg,
        Err(msg) => {
            if msg.is_empty() {
                // --help was requested
                return;
            }
            eprintln!("error: {msg}");
            eprintln!("Run with --help for usage.");
            process::exit(1);
        }
    };

    if let Err(err) = run_fuzzer(&config) {
        eprintln!("Fatal error: {err}");
        process::exit(1);
    }
}

/// Main fuzzer loop.
fn run_fuzzer(config: &Config) -> io::Result<()> {
    println!("anacron differential fuzzer");
    println!("  original binary: {}", config.original_bin);
    println!("  rust binary:     {}", config.rust_bin);
    println!("  iterations:      {}", config.iterations);
    println!("  seed:            {}", config.seed);
    println!("  timeout:         {}s", config.timeout.as_secs());
    println!("  output dir:      {}", config.output_dir.display());
    println!();

    fs::create_dir_all(&config.output_dir)?;

    let mut rng = Rng::new(config.seed);
    let mut found: u64 = 0;

    for iter in 0..config.iterations {
        // Print progress every 100 iterations.
        if iter.checked_rem(100) == Some(0) {
            print_progress(iter, config.iterations, found);
        }

        let case = gen_test_case(&mut rng);

        // Use a per-case temp directory so runs are fully isolated.
        let tmp_dir = make_temp_dir(iter)?;

        let run_result = run_test_case(
            &RunConfig {
                original_bin: &config.original_bin,
                rust_bin: &config.rust_bin,
                timeout: config.timeout,
                tmp_dir: &tmp_dir,
            },
            &case,
        );

        let (orig, rust) = match run_result {
            Ok(pair) => pair,
            Err(err) => {
                eprintln!("Warning: iteration {iter} failed to execute: {err}");
                drop(fs::remove_dir_all(&tmp_dir));
                continue;
            }
        };

        let discrepancies = compare(&orig, &rust, &case.mode);

        if !discrepancies.is_empty() {
            found = found.saturating_add(1);
            if let Err(err) = save_case(&config.output_dir, found, &case, &orig, &rust, &discrepancies) {
                eprintln!("Warning: failed to save case {found}: {err}");
            }
            println!(
                "  [!] Discrepancy found (case-{found}): {} difference(s)",
                discrepancies.len()
            );
            for discrepancy in &discrepancies {
                println!("      {}", format_discrepancies(slice::from_ref(discrepancy)));
            }
        }

        // Clean up the temp directory.
        drop(fs::remove_dir_all(&tmp_dir));
    }

    print_summary(config.iterations, found, &config.output_dir);
    Ok(())
}

// ---------------------------------------------------------------------------
// Utilities
// ---------------------------------------------------------------------------

/// Returns a seed derived from the current time and process ID.
fn default_seed() -> u64 {
    let micros = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros();
    let pid = u128::from(process::id());
    #[allow(clippy::cast_possible_truncation, reason = "truncation produces an adequate seed")]
    let seed = micros.wrapping_add(pid) as u64;
    seed
}

/// Creates a uniquely-named temporary directory for one iteration.
fn make_temp_dir(iteration: u64) -> io::Result<PathBuf> {
    let path = env::temp_dir().join(format!("anacron-fuzz-{iteration}"));
    fs::create_dir_all(&path)?;
    Ok(path)
}

/// Prints usage information.
fn print_usage() {
    println!("Usage: anacron-fuzzer [OPTIONS]");
    println!();
    println!("Options:");
    println!("  --original <path>    Path to original anacron binary [default: {DEFAULT_ORIGINAL_BINARY}]");
    println!("  --rust <path>        Path to anacron-rs binary       [default: {DEFAULT_RUST_BINARY}]");
    println!("  --iterations <n>     Number of fuzz iterations       [default: {DEFAULT_ITERATIONS}]");
    println!("  --output <dir>       Output directory for failures   [default: {DEFAULT_OUTPUT_DIR}]");
    println!("  --seed <n>           PRNG seed (u64)                 [default: time + pid]");
    println!("  --timeout <secs>     Per-process timeout in seconds  [default: {DEFAULT_TIMEOUT_SECS}]");
    println!("  --help               Print this message");
    println!();
    println!("Description:");
    println!("  Runs both binaries with the same fuzz-generated inputs and reports any");
    println!("  discrepancies in exit code or spool-file state.");
}
