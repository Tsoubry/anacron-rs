use std::{fs, path::Path};

use simplelog::{Config, LevelFilter, SimpleLogger, WriteLogger};

// TODO: use https://docs.rs/syslog/latest/syslog/ instead
// TODO: levelfilter from env
const LEVELFILTER: LevelFilter = LevelFilter::Debug;

pub fn init_logger() {
    let _ = SimpleLogger::init(LEVELFILTER, Config::default());
}

pub fn init_file_logger(logfile: &str) {
    let file_path = Path::new(logfile);

    if let Some(parent) = file_path.parent() {
        fs::create_dir_all(parent).unwrap();
    }

    let file = fs::File::create(file_path).unwrap();

    let _ = WriteLogger::init(LEVELFILTER, Config::default(), file);
}
