use std::{borrow::Cow, env, fs, path::Path};

use nix::unistd::Uid;
use simplelog::{Config, LevelFilter, SimpleLogger, WriteLogger};

// TODO: use https://docs.rs/syslog/latest/syslog/ instead
// TODO: levelfilter from env
const LEVELFILTER: LevelFilter = LevelFilter::Debug;

pub fn init_logger() {
    let _ = SimpleLogger::init(LEVELFILTER, Config::default());
}

pub fn init_file_logger(logfile: &Option<String>) {
    let picked_dir = pick_log_dir(logfile);

    let file_path = Path::new(picked_dir.as_ref());

    if let Some(parent) = file_path.parent() {
        fs::create_dir_all(parent).unwrap();
    }

    let file = fs::File::create(file_path).unwrap();

    let _ = WriteLogger::init(LEVELFILTER, Config::default(), file);
}

fn pick_log_dir(logfile: &Option<String>) -> Cow<str> {
    if let Some(path) = logfile {
        Cow::Borrowed(path.as_str())
    } else if Uid::effective().is_root() {
        Cow::Borrowed("/var/log/anacron.log")
    } else {
        let base_path = env::var("XDG_STATE_HOME").ok().unwrap_or_else(|| {
            let home = env::var("HOME").unwrap();
            format!("{home}/.local/state")
        });

        Cow::Owned(format!("{base_path}/anacron/anacron.log"))
    }
}
