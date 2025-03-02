use std::env;

use argv::Iter;
use getargs::{Opt, Options};

use crate::error::{CriticalError, ProcessResult};

pub const PROGRAM_NAME: &'static str = "anacron";

#[derive(Debug)]
pub struct CliArgs<'a> {
    pub serialize: bool,
    pub force: bool,
    pub now: bool,
    pub no_daemon: bool,
    pub quiet: bool,
    pub update_only: bool,
    pub anacrontab: &'a str,
    pub test: bool,
    pub spooldir: &'a str,
    pub quick_exit: bool,
    pub jobs: Option<Vec<&'a str>>,
}

impl<'a> Default for CliArgs<'a> {
    fn default() -> Self {
        Self {
            serialize: false,
            force: false,
            now: false,
            no_daemon: false,
            quiet: false,
            update_only: false,
            anacrontab: "/etc/anacrontab", // TODO: ensure directory exists
            test: false,
            spooldir: "/var/spool/anacron", // TODO: ensure directory exists
            quick_exit: false,
            jobs: None,
        }
    }
}

impl<'a> CliArgs<'a> {

    pub fn parse(args: Iter) -> ProcessResult<'a, Self> {
        let mut cli_args = Self::default();

        let mut input_args = args.skip(1).map(|os| { os.to_str() });

        // if input_args.any(|element| element.is_none()) {
        //     return Err(CriticalError::ArgParseError("one or more arguments couldn't be converted to UTF-8"))
        // };

        let mut opts = Options::new(input_args.flatten());

        while let Some(opt) = opts.next_opt().map_err(|_| CriticalError::ArgParseError("argument parsing error"))? {

            match opt {
                Opt::Short('h') => { print_usage(); 
                    cli_args.quick_exit = true;
                },
                Opt::Short('s') => cli_args.serialize = true,
                Opt::Short('f') => cli_args.force = true,
                Opt::Short('n') => cli_args.now = true,
                Opt::Short('d') => cli_args.no_daemon = true,
                Opt::Short('q') => cli_args.quiet = true,
                Opt::Short('u') => cli_args.update_only = true,
                Opt::Short('t') => {
                    if let Ok(value) = opts.value() {
                        cli_args.anacrontab = value; // TODO: error if err
                    }
                }
                Opt::Short('V') => { print_version();
                    cli_args.quick_exit = true; },
                Opt::Short('T') => cli_args.test = true,
                Opt::Short('S') => {
                    if let Ok(value) = opts.value() {
                        cli_args.spooldir = value;
                    }
                }
                _ => return Err(CriticalError::ArgError(opt)),
            }
        }

        if !opts.is_empty() {
            cli_args.jobs = Some(opts.positionals().collect())
        }
        Ok(cli_args)
    }
}


fn print_usage() {
    println!("Usage:");
    println!(" {} [options] [job] ...", PROGRAM_NAME);
    println!(" {} -T [-t anacrontab-file]", PROGRAM_NAME);
    println!("\nOptions:");
    println!(" -s         Serialize execution of jobs");
    println!(" -f         Force execution of jobs, even before their time");
    println!(" -n         Run jobs with no delay, implies -s");
    println!(" -d         Don't fork to the background");
    println!(" -q         Suppress stderr messages, only applicable with -d");
    println!(" -u         Update the timestamps without actually running anything");
    println!(" -V         Print version information");
    println!(" -h         Print this message");
    println!(" -t <file>  Use alternative anacrontab");
    println!(" -T         Test an anacrontab");
    println!(" -S <dir>   Select a different spool directory");
    println!("\nSee the anacron(8) manpage for more details.");
}

fn print_version() {
    let version = env!("CARGO_PKG_VERSION");
    println!("Anacron {version}");
    println!(
        "Anacron-rs is an Anacron rewrite in Rust, see original project in <https://github.com/cronie-crond/cronie/blob/master/README.anacron>"
    )
}

// #[cfg(test)]
// mod tests {
//     use super::*;

//     #[test]
//     fn test_parser() {

//         let help = CliArgs::parse();

//         // assert_eq!()

//     }

// }