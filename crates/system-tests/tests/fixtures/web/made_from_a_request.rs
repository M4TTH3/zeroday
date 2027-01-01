//! A type is made from a request if it has one of these traits.

#[derive(ApiRequest)]
struct ByApiRequest(String);

#[derive(ExclusiveExtractor)]
struct ByExclusiveExtractor(String);

#[derive(Extractible)]
struct ByExtractible(String);

#[derive(FromConn)]
struct ByFromConn(String);

#[derive(FromData)]
struct ByFromData(String);

#[derive(FromRequest)]
struct ByFromRequest(String);

#[derive(FromRequestParts)]
struct ByFromRequestParts(String);

#[derive(Multipart)]
struct ByMultipart(String);

#[derive(OptionalFromRequest)]
struct ByOptionalFromRequest(String);

#[derive(OptionalFromRequestParts)]
struct ByOptionalFromRequestParts(String);

#[derive(SharedExtractor)]
struct BySharedExtractor(String);

#[derive(ToParameters)]
struct ByToParameters(String);

#[derive(TryFromConn)]
struct ByTryFromConn(String);

#[derive(TypedPath)]
struct ByTypedPath(String);

async fn take_api_request(one: ByApiRequest) {
    sqlx::query(&one.0).execute(&db()).await; // expect: sql-injection
}

async fn take_exclusive_extractor(one: ByExclusiveExtractor) {
    sqlx::query(&one.0).execute(&db()).await; // expect: sql-injection
}

async fn take_extractible(one: ByExtractible) {
    sqlx::query(&one.0).execute(&db()).await; // expect: sql-injection
}

async fn take_from_conn(one: ByFromConn) {
    sqlx::query(&one.0).execute(&db()).await; // expect: sql-injection
}

async fn take_from_data(one: ByFromData) {
    sqlx::query(&one.0).execute(&db()).await; // expect: sql-injection
}

async fn take_from_request(one: ByFromRequest) {
    sqlx::query(&one.0).execute(&db()).await; // expect: sql-injection
}

async fn take_from_request_parts(one: ByFromRequestParts) {
    sqlx::query(&one.0).execute(&db()).await; // expect: sql-injection
}

async fn take_multipart(one: ByMultipart) {
    sqlx::query(&one.0).execute(&db()).await; // expect: sql-injection
}

async fn take_optional_from_request(one: ByOptionalFromRequest) {
    sqlx::query(&one.0).execute(&db()).await; // expect: sql-injection
}

async fn take_optional_from_request_parts(one: ByOptionalFromRequestParts) {
    sqlx::query(&one.0).execute(&db()).await; // expect: sql-injection
}

async fn take_shared_extractor(one: BySharedExtractor) {
    sqlx::query(&one.0).execute(&db()).await; // expect: sql-injection
}

async fn take_to_parameters(one: ByToParameters) {
    sqlx::query(&one.0).execute(&db()).await; // expect: sql-injection
}

async fn take_try_from_conn(one: ByTryFromConn) {
    sqlx::query(&one.0).execute(&db()).await; // expect: sql-injection
}

async fn take_typed_path(one: ByTypedPath) {
    sqlx::query(&one.0).execute(&db()).await; // expect: sql-injection
}

// Here we see what is in it, and that is never from the visitor.
struct Fixed(String);

impl FromData for Fixed {
    async fn from_data(_: &Request, _: Data) -> Outcome<Self> {
        Fixed("users".to_owned())
    }
}

struct Known(String);

impl FromRequest for Known {
    fn from_request(_: &HttpRequest, _: &mut Payload) -> Result<Self, Error> {
        Ok(Known("users".to_owned()))
    }
}

struct Chosen(String);

impl<S> FromRequestParts<S> for Chosen {
    async fn from_request_parts(_: &mut Parts, _: &S) -> Result<Self, Error> {
        Ok(Chosen("users".to_owned()))
    }
}

async fn take_fixed(one: Fixed, two: Known, three: Chosen) {
    sqlx::query(&one.0).execute(&db()).await;
    sqlx::query(&two.0).execute(&db()).await;
    sqlx::query(&three.0).execute(&db()).await;
}
