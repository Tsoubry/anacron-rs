use simplelog::{WriteLogger, LevelFilter, Config};

use std::fs::File;

pub fn init_logger(logfile: &str) {

    let _ = WriteLogger::init(LevelFilter::Info, Config::default(), File::create(logfile).unwrap());

}
