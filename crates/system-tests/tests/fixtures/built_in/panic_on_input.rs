use byteorder::{BigEndian, ReadBytesExt};

pub fn read_name(mut data: &[u8]) -> io::Result<&[u8]> {
    let length = data.read_u16::<BigEndian>()?; // route: panic-on-input
    let (name, _) = data.split_at(length.into()); // expect: panic-on-input
    Ok(name)
}

pub fn read_title(mut data: &[u8]) -> io::Result<&[u8]> {
    let length = data.read_u16::<BigEndian>()?;
    let title = data.get(..length.into());
    title.ok_or(io::ErrorKind::UnexpectedEof.into())
}

pub fn preview(text: &str) -> &str {
    &text[..text.floor_char_boundary(200)]
}
