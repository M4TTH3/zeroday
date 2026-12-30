pub fn read_kind(data: &[u8]) -> io::Result<u8> {
    Ok(data[0]) // expect: panic-on-input
}

pub fn read_version(data: &[u8]) -> io::Result<u8> {
    if data.len() < 2 {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(data[1])
}

pub fn shorten(text: &str) -> &str {
    if text.len() > 200 { &text[..200] } else { text } // expect: panic-on-input
}

pub fn preview(text: &str) -> &str {
    &text[..text.floor_char_boundary(200)]
}
