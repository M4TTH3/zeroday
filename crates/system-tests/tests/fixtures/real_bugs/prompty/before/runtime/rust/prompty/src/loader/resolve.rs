fn resolve_file(name: &str, folder: &Path) -> Result<Value, LoadError> {
    let path = folder.join(name);
    let text = std::fs::read_to_string(&path)?; // expect: prompty
    Ok(serde_json::from_str(&text)?)
}
