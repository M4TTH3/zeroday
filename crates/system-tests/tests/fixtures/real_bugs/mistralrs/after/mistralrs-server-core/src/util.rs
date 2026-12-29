use crate::media_source::{Origin, load_media_source};

#[derive(Deserialize)]
pub struct ChatRequest {
    image: String,
}

pub async fn chat(Json(request): Json<ChatRequest>) -> Result<Vec<u8>, Error> {
    parse_image_url(&request.image, Origin::Server).await
}

pub async fn parse_image_url(source: &str, from: Origin) -> Result<Vec<u8>, Error> {
    load_media_source(source, from).await
}
