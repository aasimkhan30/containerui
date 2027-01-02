//! Finding a port on this computer for a new container.

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::time::Duration;

/// Who has a port.
#[derive(Clone, Debug, PartialEq)]
pub enum Holder {
    /// A container, on any engine, by name.
    Container(String),
    /// Some other program, or the system keeps it for itself.
    Other,
}

/// The port to use, and who has the one that was wanted when that isn't it.
#[derive(Clone, Debug, PartialEq)]
pub struct Pick {
    pub port: u16,
    pub wanted: u16,
    pub taken_by: Option<Holder>,
}

/// The wanted port, or the next one that neither a container nor another program has.
pub async fn pick(wanted: u16, containers: &HashMap<u16, String>) -> Pick {
    let mut port = wanted;
    let mut taken_by = None;
    while let Some(holder) = holder(port, containers).await {
        taken_by.get_or_insert(holder);
        match port.checked_add(1) {
            Some(next) => port = next,
            // Nothing above is free: say so and leave the choice to the user.
            None => return Pick { port: wanted, wanted, taken_by },
        }
    }
    Pick { port, wanted, taken_by }
}

/// Who has a port, if anyone.
pub async fn holder(port: u16, containers: &HashMap<u16, String>) -> Option<Holder> {
    match containers.get(&port) {
        Some(name) => Some(Holder::Container(name.clone())),
        None if in_use(port).await => Some(Holder::Other),
        None => None,
    }
}

async fn in_use(port: u16) -> bool {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    if let Err(e) = TcpListener::bind(address) {
        // Windows also keeps some ranges for itself, and says access is denied. Elsewhere that only
        // means this program may not use a low port, which the engine may.
        return e.kind() == std::io::ErrorKind::AddrInUse || (cfg!(windows) && e.kind() == std::io::ErrorKind::PermissionDenied);
    }
    // Windows lets one program listen on 127.0.0.1 while another listens everywhere, so ask as well.
    // A refusal takes it about two seconds; a port in use answers at once.
    tokio::time::timeout(Duration::from_millis(60), tokio::net::TcpStream::connect(address)).await.is_ok_and(|r| r.is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_past_containers_and_programs() {
        crate::runtime().block_on(async {
            // A program listening on every address, with a container recorded on the port before it.
            let (listener, port) = loop {
                let l = TcpListener::bind("0.0.0.0:0").unwrap();
                let p = l.local_addr().unwrap().port();
                if (2000..60000).contains(&p) {
                    break (l, p);
                }
            };
            let containers = HashMap::from([(port - 1, "shop-db".to_string())]);
            let got = pick(port - 1, &containers).await;
            assert!(got.port > port, "{got:?}");
            assert_eq!(got.taken_by, Some(Holder::Container("shop-db".into())));
            assert_eq!(pick(port, &containers).await.taken_by, Some(Holder::Other));
            drop(listener);
            let free = pick(got.port, &HashMap::new()).await;
            assert_eq!((free.port, free.taken_by), (got.port, None));
        });
    }
}
