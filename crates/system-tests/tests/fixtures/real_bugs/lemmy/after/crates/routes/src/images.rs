#[derive(Deserialize, Clone)]
pub struct ImageGetParams {
    format: Option<String>,
}

impl ImageGetParams {
    fn process_url(&self, src: &str, server: &str) -> String {
        let format = self.format.as_deref().map_or(FileType::Jpg, file_type);
        format!("{server}image/process.{format}?src={src}")
    }
}

async fn get_full_res_image(
    web::Query(params): web::Query<ImageGetParams>,
    client: web::Data<ClientWithMiddleware>,
    app: web::Data<App>,
) -> Result<HttpResponse> {
    let url = params.process_url("a.jpg", &app.server);
    let answer = client.get(url).send().await?;
    Ok(HttpResponse::Ok().streaming(answer.bytes_stream()))
}

#[derive(Display)]
enum FileType {
    Jpg,
    Png,
}

fn file_type(name: &str) -> FileType {
    match name {
        "png" => FileType::Png,
        _ => FileType::Jpg,
    }
}
