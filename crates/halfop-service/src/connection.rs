//! The connection to a server, with or without TLS.

use std::io::{self, ErrorKind};
use std::sync::Arc;
use std::time::Duration;

use rustls::pki_types::ServerName;
use rustls::{ClientConfig, RootCertStore};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use tokio::net::{TcpStream, lookup_host};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::time::timeout;
use tokio_rustls::TlsConnector;

use crate::hub::ConnectionId;
use crate::run::Input;

/// A name can have an address that does not answer, for example over IPv6. The next one gets its turn.
const ADDRESS_LIMIT: Duration = Duration::from_secs(8);
const TLS_LIMIT: Duration = Duration::from_secs(15);
/// The time for the last words to a server.
const GOODBYE_LIMIT: Duration = Duration::from_secs(2);

#[derive(Clone, Debug)]
pub struct Address {
    pub host: String,
    pub port: u16,
    pub tls: bool,
}

/// Connects in a task of its own. The connection ends when the returned sender goes away.
pub fn open(
    id: ConnectionId,
    address: Address,
    inputs: UnboundedSender<Input>,
) -> UnboundedSender<Vec<u8>> {
    let (sender, receiver) = unbounded_channel();
    tokio::spawn(async move {
        let result = connect(id, &address, &inputs, receiver).await;
        let reason = match result {
            Ok(()) => "The server closed the connection".to_owned(),
            Err(error) => describe(&error),
        };
        // The background part is about to end if the channel is closed.
        let _ = inputs.send(Input::Disconnected(id, reason));
    });
    sender
}

async fn connect(
    id: ConnectionId,
    address: &Address,
    inputs: &UnboundedSender<Input>,
    receiver: UnboundedReceiver<Vec<u8>>,
) -> io::Result<()> {
    let stream = reach(address).await?;
    stream.set_nodelay(true)?;
    if !address.tls {
        return talk(id, stream, inputs, receiver).await;
    }
    let name = ServerName::try_from(address.host.clone())
        .map_err(|_| io::Error::new(ErrorKind::InvalidInput, "This is not the name of a server"))?;
    let connector = TlsConnector::from(Arc::new(tls_config()?));
    let stream = timeout(TLS_LIMIT, connector.connect(name, stream))
        .await
        .map_err(|_| io::Error::from(ErrorKind::TimedOut))??;
    talk(id, stream, inputs, receiver).await
}

async fn reach(address: &Address) -> io::Result<TcpStream> {
    let mut last = io::Error::new(ErrorKind::NotFound, "No address was found for this server");
    for address in lookup_host((address.host.as_str(), address.port)).await? {
        match timeout(ADDRESS_LIMIT, TcpStream::connect(address)).await {
            Ok(Ok(stream)) => return Ok(stream),
            Ok(Err(error)) => last = error,
            Err(_) => last = ErrorKind::TimedOut.into(),
        }
    }
    Err(last)
}

fn tls_config() -> io::Result<ClientConfig> {
    let mut roots = RootCertStore::empty();
    let certificates = rustls_native_certs::load_native_certs();
    roots.add_parsable_certificates(certificates.certs);
    if roots.is_empty() {
        return Err(io::Error::new(
            ErrorKind::NotFound,
            "No trusted certificates were found on this system",
        ));
    }
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    Ok(ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(io::Error::other)?
        .with_root_certificates(roots)
        .with_no_client_auth())
}

async fn talk(
    id: ConnectionId,
    stream: impl AsyncRead + AsyncWrite,
    inputs: &UnboundedSender<Input>,
    mut receiver: UnboundedReceiver<Vec<u8>>,
) -> io::Result<()> {
    let (mut reader, mut writer) = tokio::io::split(stream);
    let _ = inputs.send(Input::Connected(id));
    let read = async {
        let mut buffer = vec![0; 16 * 1024];
        loop {
            match reader.read(&mut buffer).await {
                Ok(0) => return Ok(()),
                // Many servers end TLS without the message that says so.
                Err(error) if error.kind() == ErrorKind::UnexpectedEof => return Ok(()),
                Err(error) => return Err(error),
                Ok(count) => {
                    if inputs.send(Input::Received(id, buffer[..count].to_vec())).is_err() {
                        return Ok(());
                    }
                }
            }
        }
    };
    let write = async {
        while let Some(bytes) = receiver.recv().await {
            writer.write_all(&bytes).await?;
            writer.flush().await?;
        }
        // The hub closed the connection.
        let _ = timeout(GOODBYE_LIMIT, writer.shutdown()).await;
        Ok(())
    };
    tokio::pin!(read);
    tokio::select! {
        result = &mut read => result,
        result = write => {
            // The server closes the connection too. An earlier end here can destroy the goodbye on its way.
            let _ = timeout(GOODBYE_LIMIT, read).await;
            result
        }
    }
}

/// A reason that a person understands.
fn describe(error: &io::Error) -> String {
    let certificate = error.get_ref().and_then(|error| error.downcast_ref::<rustls::Error>());
    match (certificate, error.kind()) {
        (Some(rustls::Error::InvalidCertificate(reason)), _) => {
            format!("The certificate of the server is not trusted: {reason}")
        }
        (Some(rustls::Error::InvalidMessage(_)), _) => {
            "The server does not speak TLS on this port".to_owned()
        }
        (_, ErrorKind::ConnectionRefused) => "The server refused the connection".to_owned(),
        (_, ErrorKind::TimedOut) => "The server does not answer".to_owned(),
        _ => error.to_string(),
    }
}
