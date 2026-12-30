use std::net::Ipv4Addr;

pub async fn fetch(url: &Url) -> Result<Bytes, Error> {
    for address in lookup_host(url).await? {
        if is_internal(address) || is_blocked(address) {
            return Err(Error::Blocked);
        }
    }
    download(url).await
}

fn is_internal(ip: Ipv4Addr) -> bool {
    ip.is_private() || ip.is_loopback() // expect: incomplete-address-check
}

fn is_blocked(ip: Ipv4Addr) -> bool {
    ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_unspecified()
}
