use tracing::{debug, info};

#[derive(Debug)]
pub struct Account {
    name: String,
    api_key: String,
}

#[derive(Debug)]
pub struct Token(secrecy::SecretString);

pub fn connect(account: &Account, password: &str) -> Client {
    info!("connecting as {}", account.name);
    info!("connecting with {password}"); // expect: secret-in-log
    debug!("the account is {account:?}"); // expect: secret-in-log
    Client::new(&account.api_key, password)
}

pub fn refresh(token: &Token, password_length: usize) {
    debug!("refreshing {token:?} with {password_length} letters");
}
