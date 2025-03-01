use argv::Iter;
use getargs::{Options, Opt};
use std::borrow::Cow;
use nix::unistd::Uid;

use std::env;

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
    pub log: Cow<'a, str>,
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
            log: default_log_dir(),
            jobs: None,
        }
    }
}

impl<'a> CliArgs<'a> {

    pub fn parse(args: Iter) -> Self {

        let mut cli_args = Self::default();

        let input_args = args.skip(1).map(|os| {
            os.to_str()
                .expect("argument couldn't be converted to UTF-8") // TODO
        });

        let mut opts = Options::new(input_args);

        while let Some(opt) = opts.next_opt().expect("argument parsing error") { // TODO: errors
        
            match opt {
                Opt::Short('h') | Opt::Long("help") => { /* print help... */ }
                Opt::Short('v') => { /* print version, or increment verbosity, or... */ }
                // TODO: also author and more info
                Opt::Short('s') => { cli_args.serialize = true }, // Serialize execution of jobs
                Opt::Short('f') => { cli_args.force = true }, // Force execution of jobs, even before their time
                Opt::Short('n') => { cli_args.now = true }, // Run jobs with no delay, implies -s
                Opt::Short('d') => { cli_args.no_daemon = true }, // Don't fork to the background
                Opt::Short('q') => { cli_args.quiet = true }, // Suppress stderr messages, only applicable with -d
                Opt::Short('u') => { cli_args.update_only = true }, // Update the timestamps without actually running anything
                Opt::Short('t') => { if let Ok(value) = opts.value() {
                    cli_args.anacrontab = value; // TODO: error if err
                } }, // Use this anacrontab
                Opt::Short('V') => { 
                    let version = env!("CARGO_PKG_VERSION");
                    eprintln!("Anacron {version}");
                 }, // Print version information
                Opt::Short('T') => { cli_args.test = true }, // Test an anacrontab
                Opt::Short('S') => { if let Ok(value) = opts.value() {
                    cli_args.spooldir = value;
                } }, // Select a different spool directory
                Opt::Short('l') => { if let Ok(value) = opts.value() {
                    cli_args.log = Cow::Borrowed(value);
                }}, // Select a log file
                _ => panic!("anacron: invalid option: {}\ntype: `anacron -h' for more information", opt)
            }
        }

        if !opts.is_empty() {
            cli_args.jobs = Some(opts
                .positionals()
                .collect()
            )
        }

        cli_args

    }

}

fn default_log_dir<'a>() -> Cow<'a, str> {
    if Uid::effective().is_root() {
       Cow::Borrowed("/var/log/anacron.log")
   } else {
       let base_path = env::var("XDG_STATE_HOME").ok().unwrap_or_else(|| {
           let home = env::var("HOME").unwrap();
           format!("{home}/.local/state")
       });

       Cow::Owned(format!("{base_path}/anacron/anacron.log"))
   }
}


// #[derive(Parser, Debug)]
// #[command(name = "Anacron")]
// #[command(
//     author = "Itai Tzur <itzur@actcom.co.il>, Sean 'Shaleh' Perry <shaleh@debian.org>, Pascal Hakim <pasc@redellipse.net>"
// )]
// #[command(version)]
// #[command(
//     about = "Anacron rewrite in Rust, see original project in <https://github.com/cronie-crond/cronie/blob/master/README.anacron>"
// )]
// pub struct Args {
//     /// Serialize execution of jobs
//     #[arg(short = 's', long)]
//     pub serialize: bool,

//     /// Force execution of jobs, even before their time
//     #[arg(short = 'f', long)]
//     pub force: bool,

//     /// Run jobs with no delay, implies -s
//     #[arg(short = 'n', long, conflicts_with = "serialize")]
//     pub now: bool,

//     /// Don't fork to the background
//     #[arg(short = 'd', long)]
//     pub no_daemon: bool,

//     /// Suppress stderr messages, only applicable with -d
//     #[arg(short = 'q', long, requires = "no_daemon")]
//     pub quiet: bool,

//     /// Update the timestamps without actually running anything
//     #[arg(short = 'u', long)]
//     pub update_only: bool,

//     /// Use alternative anacrontab
//     #[arg(short = 't', long, value_name = "FILE")]
//     pub anacrontab: Option<String>,

//     /// Test an anacrontab
//     #[arg(short = 'T', long)]
//     pub test: bool,

//     /// Select a different spool directory
//     #[arg(short = 'S', long, value_name = "DIR")]
//     pub spooldir: Option<String>,

//     /// Log file
//     #[arg(short = 'l', long, value_name = "FILE")]
//     pub log: Option<String>,

//     /// Jobs to run
//     #[arg(last = true)]
//     pub jobs: Vec<String>,
// }

// if let Some(path) = logfile {
//     Cow::Borrowed(path.as_str())
// }


