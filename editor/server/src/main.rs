//! Optional stdio transport for other editors and protocol testing.
use lsp_server::Message;
use rattle_soroban_lsp::Server;
use std::io::{self, Write};

fn main() -> io::Result<()> {
    let mut server = Server::default();
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    while let Some(message) = Message::read(&mut input)? {
        if matches!(&message, Message::Notification(n) if n.method=="exit") {
            break;
        }
        if let Some(reply) = server.handle(message) {
            reply.write(&mut output)?;
            output.flush()?;
        }
    }
    Ok(())
}
