//@ safe u1
fn show(id: Id, cache: &Cache) -> User {
    if !cache.contains_key(&id) { return User::guest(); }
    cache.get(&id).unwrap().clone()
}

//@ safe u2
fn profile(user: Option<User>) -> Response {
    if user.is_none() { return not_found(); }
    render(user.unwrap())
}

//@ safe u3
fn newest(items: &[Item]) -> Option<Id> {
    if items.is_empty() { return None; }
    Some(items.first().unwrap().id)
}

//@ safe u4
fn token(header: &str) -> Result<String, Error> {
    let parts: Vec<&str> = header.split(' ').collect();
    if parts.len() != 2 { return Err(Error::BadHeader); }
    Ok(parts.get(1).unwrap().to_string())
}

//@ safe u5
fn open(stack: &mut Vec<Tag>, tag: Tag) -> &Tag {
    stack.push(tag);
    stack.last().unwrap()
}

//@ safe u6
fn conn(&mut self) -> &Conn {
    if self.conn.is_none() { self.conn = Some(Conn::open(&self.url)); }
    self.conn.as_ref().unwrap()
}

//@ bug u7
fn show(id: Id, cache: &Cache) -> User {
    cache.get(&id).unwrap().clone()
}

//@ bug u8
fn auth(req: &Request) -> String {
    let h = req.headers().get("Authorization").unwrap();
    h.to_str().unwrap_or("").to_string()
}

//@ bug u9
fn list(q: Query) -> Page {
    let page = q.page.parse::<u32>().unwrap();
    load_page(page)
}

//@ bug u10
fn owner(id: Id, owner_id: Id, cache: &Cache) -> User {
    if !cache.contains_key(&id) { return User::guest(); }
    cache.get(&owner_id).unwrap().clone()
}

//@ bug u11
fn profile(user: Option<User>) -> Response {
    if user.is_none() { warn!("no user in session"); }
    render(user.unwrap())
}

//@ bug u12
fn receipt(order: Option<Order>, is_admin: bool) -> Response {
    if order.is_some() || is_admin { return print(order.unwrap()); }
    not_found()
}

//@ bug u13
fn diff(old: &[Row], new: &[Row]) -> Option<Row> {
    if old.is_empty() { return None; }
    Some(new.first().unwrap().clone())
}
