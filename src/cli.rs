use std::{env, rc::Rc};

use argv::Iter;
use getargs::{Opt, Options};

use crate::error::{CriticalError, ProcessResult};

pub const PROGRAM_NAME: &str = "anacron-rs";
pub const PROGRAM_NAME_UPPER: &str = "Anacron-rs";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LongOption {
    Anacrontab,
    Force,
    Help,
    NoDaemon,
    Now,
    Quiet,
    Serialize,
    Spooldir,
    TestingOnly,
    UpdateOnly,
    Version,
}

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
                Opt::Long(opt_string) => match parse_long_option(opt_string) {
                    Some(LongOption::Anacrontab) => match opts.value() {
                        Ok(value) => cli_args.anacrontab = value,
                        Err(_) => return Err(CriticalError::Arg(Rc::from("--tab with no argument"))),
                    },
                    Some(LongOption::Force) => cli_args.force = true,
                    Some(LongOption::Help) => {
                        print_usage();
                        cli_args.quick_exit = true;
                    }
                    Some(LongOption::NoDaemon) => cli_args.no_daemon = true,
                    Some(LongOption::Now) => {
                        cli_args.now = true;
                        cli_args.serialize = true;
                    }
                    Some(LongOption::Quiet) => cli_args.quiet = true,
                    Some(LongOption::Serialize) => cli_args.serialize = true,
                    Some(LongOption::Spooldir) => match opts.value() {
                        Ok(value) => cli_args.spooldir = value,
                        Err(_) => return Err(CriticalError::Arg(Rc::from("--spooldir with no argument"))),
                    },
                    Some(LongOption::TestingOnly) => cli_args.testing_only = true,
                    Some(LongOption::UpdateOnly) => cli_args.update_only = true,
                    Some(LongOption::Version) => {
                        print_version();
                        cli_args.quick_exit = true;
                    }
                    None => {
                        let option = opt_string.strip_prefix("--").unwrap_or(opt_string);
                        return Err(CriticalError::Arg(Rc::from(format!("--{option} not recognized"))));
                    }
                },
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
             \nGNU-style long options are also available (for example: --help, --version).\n\
             \nSee the anacron(8) manpage for more details.\n"
    );
}

fn print_version() {
    let version = env!("CARGO_PKG_VERSION");
    print!(
        "{PROGRAM_NAME_UPPER} {version}\n\
        {PROGRAM_NAME_UPPER} is a rewrite of Anacron in Rust.\n\
        For the original project, check <https://github.com/cronie-crond/cronie/blob/master/README.anacron>.\n"
    );
}

fn parse_long_option(option: &str) -> Option<LongOption> {
    match option.strip_prefix("--").unwrap_or(option) {
        "help" => Some(LongOption::Help),
        "serialize" => Some(LongOption::Serialize),
        "force" => Some(LongOption::Force),
        "now" => Some(LongOption::Now),
        "no-daemon" => Some(LongOption::NoDaemon),
        "quiet" => Some(LongOption::Quiet),
        "update-only" => Some(LongOption::UpdateOnly),
        "version" => Some(LongOption::Version),
        "tab" | "anacrontab" => Some(LongOption::Anacrontab),
        "test" => Some(LongOption::TestingOnly),
        "spooldir" => Some(LongOption::Spooldir),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{LongOption, parse_long_option};

    #[test]
    fn parse_known_long_options() {
        assert!(matches!(parse_long_option("help"), Some(LongOption::Help)));
        assert!(matches!(parse_long_option("version"), Some(LongOption::Version)));
        assert!(matches!(
            parse_long_option("no-daemon"),
            Some(LongOption::NoDaemon)
        ));
        assert!(matches!(
            parse_long_option("anacrontab"),
            Some(LongOption::Anacrontab)
        ));
    }

    #[test]
    fn parse_long_options_with_prefix() {
        assert!(matches!(
            parse_long_option("--serialize"),
            Some(LongOption::Serialize)
        ));
        assert!(matches!(
            parse_long_option("--update-only"),
            Some(LongOption::UpdateOnly)
        ));
    }

    #[test]
    fn reject_unknown_long_options() {
        assert!(parse_long_option("missing").is_none());
        assert!(parse_long_option("--missing").is_none());
    }
}
