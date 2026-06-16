use std::{env, rc::Rc};

use argv::Iter;
use getargs::{Opt, Options};

use crate::error::{CriticalError, ProcessResult};

pub const PROGRAM_NAME: &str = "anacron-rs";
pub const PROGRAM_NAME_UPPER: &str = "Anacron-rs";

#[allow(
    clippy::struct_excessive_bools,
    reason = "False positive, doesn't apply for the args struct."
)]
#[derive(Debug)]
pub struct CliArgs<'cli> {
    pub anacrontab: &'cli str,
    pub force: bool,
    pub jobs: Option<Box<[&'cli str]>>,
    pub no_daemon: bool,
    pub now: bool,
    pub quick_exit: bool,
    pub quiet: bool,
    pub serialize: bool,
    pub spooldir: &'cli str,
    pub testing_only: bool,
    pub update_only: bool,
}

impl Default for CliArgs<'_> {
    fn default() -> Self {
        Self {
            anacrontab: "/etc/anacrontab",
            force: false,
            jobs: None,
            no_daemon: false,
            now: false,
            quick_exit: false,
            quiet: false,
            serialize: false,
            spooldir: "/var/spool/anacron",
            testing_only: false,
            update_only: false,
        }
    }
}

impl CliArgs<'_> {
    pub fn parse(args: Iter) -> ProcessResult<Self> {
        let mut cli_args = Self::default();

        let input_args = args.skip(1).filter_map(|os| os.to_str()); // avoid annoying utf-conversion fails

        let mut opts = Options::new(input_args);

        while let Some(opt) = opts.next_opt().map_err(|_| CriticalError::ArgParse)? {
            #[allow(
                clippy::wildcard_enum_match_arm,
                reason = "Other options should always return an error on purpose."
            )]
            match opt {
                Opt::Short('h') => {
                    print_usage();
                    cli_args.quick_exit = true;
                }
                Opt::Short('s') => cli_args.serialize = true,
                Opt::Short('f') => cli_args.force = true,
                Opt::Short('n') => {
                    cli_args.now = true;
                    cli_args.serialize = true;
                }
                Opt::Short('d') => cli_args.no_daemon = true,
                Opt::Short('q') => cli_args.quiet = true,
                Opt::Short('u') => cli_args.update_only = true,
                Opt::Short('t') => match opts.value() {
                    Ok(value) => cli_args.anacrontab = value,
                    Err(_) => return Err(CriticalError::Arg(Rc::from("-t with no argument"))),
                },
                Opt::Short('V') => {
                    print_version();
                    cli_args.quick_exit = true;
                }
                Opt::Short('T') => cli_args.testing_only = true,
                Opt::Short('S') => match opts.value() {
                    Ok(value) => cli_args.spooldir = value,
                    Err(_) => return Err(CriticalError::Arg(Rc::from("-S with no argument"))),
                },
                Opt::Long(opt_string) => return Err(CriticalError::Arg(Rc::from(opt_string))),
                Opt::Short(opt_char) => {
                    return Err(CriticalError::Arg(Rc::from(format!("-{opt_char} not recognized"))));
                }
            }
        }

        if !opts.is_empty() {
            cli_args.jobs = Some(opts.positionals().collect());
        }
        Ok(cli_args)
    }
}

fn print_usage() {
    print!(
        "Usage:\n  \
             {PROGRAM_NAME} [options] [job] ...\n  \
             {PROGRAM_NAME} [-V|-h]\n  \
             {PROGRAM_NAME} -T [-t anacrontab-file]\n\
             \nOptions:\n  \
             -s         Serialize execution of jobs\n  \
             -f         Force execution of jobs, even before their time\n  \
             -n         Run jobs with no delay, implies -s\n  \
             -d         Don't fork to the background\n  \
             -q         Suppress stderr messages, only applicable with -d\n  \
             -u         Update the timestamps without actually running anything\n  \
             -V         Print version information\n  \
             -h         Print this message\n  \
             -t <file>  Use alternative anacrontab\n  \
             -T         Test an anacrontab\n  \
             -S <dir>   Select a different spool directory\n\
             \nSee the anacron(8) manpage for more details.\n"
    );
}

fn print_version() {
    let version = env!("CARGO_PKG_VERSION");
    print!(
        "{PROGRAM_NAME_UPPER} {version}\n\
        {PROGRAM_NAME_UPPER} is a rewrite of Anacron in Rust, see <https://github.com/Tsoubry/anacron-rs>.\n\
        For the original project, check <https://github.com/cronie-crond/cronie/tree/master/anacron>.\n"
    );
}
