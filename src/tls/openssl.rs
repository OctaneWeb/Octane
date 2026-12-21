#![cfg(feature = "openSSL")]
use crate::config::OctaneConfig;
use crate::server_builder::Socket;
use openssl::ssl::{Ssl, SslAcceptor, SslFiletype, SslMethod};
use std::error::Error;
use std::io::Result;
use std::pin::Pin;
use tokio_openssl::SslStream;

pub fn acceptor(settings: &OctaneConfig) -> Result<SslAcceptor> {
    let mut acceptor = SslAcceptor::mozilla_intermediate_v5(SslMethod::tls())?;
    acceptor.set_private_key_file(&settings.ssl.key, SslFiletype::PEM)?;
    acceptor.set_certificate_chain_file(&settings.ssl.cert)?;
    // acceptor.set_alpn_select_callback(|_, _| Ok(b"h2"));
    let acceptor = acceptor.build();
    Ok(acceptor)
}

/// Wrap an accepted connection and complete its server-side OpenSSL handshake.
pub async fn accept(
    acceptor: &SslAcceptor,
    stream: Socket,
) -> std::result::Result<SslStream<Socket>, Box<dyn Error + Send + Sync>> {
    let ssl = Ssl::new(acceptor.context())?;
    let mut stream = SslStream::new(ssl, stream)?;
    Pin::new(&mut stream).accept().await?;
    Ok(stream)
}
