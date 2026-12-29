pub async fn handle_download(path: web::Path<String>, app: web::Data<AppState>) -> Result<NamedFile> {
    let resource = app.store.get_resource(&path).await?;
    download_file_handler_partial(&resource, &app)
}

fn download_file_handler_partial(resource: &Resource, app: &AppState) -> Result<NamedFile> {
    let name = resource.get(urls::INTERNAL_ID)?.to_string();
    let name = sanitize_filename::sanitize(&name);
    let mut file = app.config.uploads_path.clone();
    file.push(&name);
    NamedFile::open(file)
}
