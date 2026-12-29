fn resolve_file(name: &str, folder: &Path, roots: &[PathBuf]) -> Result<Value, LoadError> {
    let path = folder.join(name).canonicalize()?;
    if !roots.iter().any(|root| path.starts_with(root)) {
        return Err(LoadError::Outside(path));
    }
    let text = std::fs::read_to_string(&path)?;
    Ok(serde_json::from_str(&text)?)
}
