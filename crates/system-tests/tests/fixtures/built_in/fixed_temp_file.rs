use std::env;
use std::fs::{self, File};
use std::process;

pub fn write_pid() -> io::Result<()> {
    let path = env::temp_dir().join("app.pid");
    fs::write(path, process::id().to_string()) // expect: fixed-temp-file
}

pub fn write_report(text: &str) -> io::Result<PathBuf> {
    let path = env::temp_dir().join(format!("report-{}", Uuid::new_v4()));
    fs::write(&path, text)?;
    Ok(path)
}

pub fn write_log(text: &str) -> io::Result<()> {
    let folder = dirs::state_dir().ok_or(io::ErrorKind::NotFound)?;
    fs::write(folder.join("app.log"), text)
}
