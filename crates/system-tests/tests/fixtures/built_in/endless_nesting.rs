pub fn parse_value(parser: &mut Parser) -> Result<Value, Error> {
    match parser.next()? {
        Token::Open => {
            let mut items = Vec::new();
            while !parser.at_end() {
                items.push(parse_value(parser)?); // expect: endless-nesting
            }
            Ok(Value::List(items))
        }
        token => Ok(Value::Word(token)),
    }
}

pub fn parse_group(parser: &mut Parser, depth: usize) -> Result<Group, Error> {
    if depth > 100 {
        return Err(Error::TooDeep);
    }
    let inner = match parser.next()? {
        Token::Open => Some(Box::new(parse_group(parser, depth + 1)?)),
        _ => None,
    };
    Ok(Group { inner })
}
