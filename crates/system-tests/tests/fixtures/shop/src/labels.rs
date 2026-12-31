use std::io::Result;
use std::path::Path;
use std::process::Command;

/// The address of a customer, for the printer.
fn save(path: &Path, address: &str) -> Result<()> {
    std::fs::write(path, address)
}

fn send(path: &Path) -> Result<()> {
    Command::new("lp").arg(path).status().map(|_| ())
}

/// If this fails, nobody can do more about it.
fn forget(path: &Path) {
    let _ = std::fs::remove_file(path);
}

pub fn print(path: &Path, address: &str) -> Result<()> {
    save(path, address)?;
    let sent = send(path);
    forget(path);
    sent
}

pub fn print_fast(path: &Path, address: &str) -> Result<()> {
    save(path, address)?; // expect: remove-the-label
    send(path)?;
    forget(path);
    Ok(())
}
