#[derive(Deserialize)]
pub struct ChatRequest {
    image: String,
}

pub async fn chat(Json(request): Json<ChatRequest>) -> Result<Vec<u8>, Error> {
    parse_image_url(&request.image).await
}

pub async fn parse_image_url(source: &str) -> Result<Vec<u8>, Error> {
    if source.starts_with("data:") {
        return Ok(DataUrl::process(source)?.decode_to_vec()?.0);
    }
    let mut bytes = Vec::new();
    File::open(source).await?.read_to_end(&mut bytes).await?; // expect: path-traversal
    Ok(bytes)
}
