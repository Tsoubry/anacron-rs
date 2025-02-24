use clap::Parser;

// TODO: use getargs crate instead

/// Anacron from project
#[derive(Parser, Debug)]
#[command(name = "Anacron")]
#[command(
    author = "Itai Tzur <itzur@actcom.co.il>, Sean 'Shaleh' Perry <shaleh@debian.org>, Pascal Hakim <pasc@redellipse.net>"
)]
#[command(version)]
#[command(
    about = "Anacron rewrite in Rust, see original project in <https://github.com/cronie-crond/cronie/blob/master/README.anacron>"
)]
pub struct Args {
    /// Serialize execution of jobs
    #[arg(short = 's', long)]
    pub serialize: bool,

    /// Force execution of jobs, even before their time
    #[arg(short = 'f', long)]
    pub force: bool,

    /// Run jobs with no delay, implies -s
    #[arg(short = 'n', long, conflicts_with = "serialize")]
    pub now: bool,

    /// Don't fork to the background
    #[arg(short = 'd', long)]
    pub no_daemon: bool,

    /// Suppress stderr messages, only applicable with -d
    #[arg(short = 'q', long, requires = "no_daemon")]
    pub quiet: bool,

    /// Update the timestamps without actually running anything
    #[arg(short = 'u', long)]
    pub update_only: bool,

    /// Use alternative anacrontab
    #[arg(short = 't', long, value_name = "FILE")]
    pub anacrontab: Option<String>,

    /// Test an anacrontab
    #[arg(short = 'T', long)]
    pub test: bool,

    /// Select a different spool directory
    #[arg(short = 'S', long, value_name = "DIR")]
    pub spooldir: Option<String>,

    /// Log file
    #[arg(short = 'l', long, value_name = "FILE")]
    pub log: Option<String>,

    /// Jobs to run
    #[arg(last = true)]
    pub jobs: Vec<String>,
}
