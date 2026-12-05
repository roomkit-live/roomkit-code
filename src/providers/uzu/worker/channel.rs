//! A private socket per generation, passed over the worker's inherited control socket.
//! Closing a generation cancels just that request. Control EOF means the peer exited.
use rustix::net::{
    RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, SendAncillaryBuffer,
    SendAncillaryMessage, SendFlags, recv, recvmsg, sendmsg,
};
use std::io::{self, IoSlice, IoSliceMut};
use std::mem::MaybeUninit;
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream as StdStream;
use tokio::io::{AsyncReadExt, Interest};
use tokio::net::UnixStream;

pub(super) const READY: u8 = 1;

pub(super) fn nonblocking(socket: StdStream) -> io::Result<UnixStream> {
    socket.set_nonblocking(true)?;
    UnixStream::from_std(socket)
}

pub(super) async fn open(control: &UnixStream) -> io::Result<UnixStream> {
    let (client, server) = StdStream::pair()?;
    control
        .async_io(Interest::WRITABLE, || {
            let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
            let fds = [server.as_fd()];
            let mut ancillary = SendAncillaryBuffer::new(&mut space);
            if !ancillary.push(SendAncillaryMessage::ScmRights(&fds)) {
                return Err(io::Error::other("Cannot pass the Uzu request socket"));
            }
            let sent = sendmsg(
                control,
                &[IoSlice::new(&[1])],
                &mut ancillary,
                SendFlags::empty(),
            )?;
            if sent != 1 {
                return Err(io::ErrorKind::WriteZero.into());
            }
            Ok(())
        })
        .await?;
    let mut client = nonblocking(client)?;
    // On macOS, releasing the last local copy while the descriptor is still
    // in transit can disconnect the new socket. Wait until the worker owns it.
    // Control EOF signals worker exit even while our copy keeps this pair open.
    let disconnected = control.async_io(Interest::READABLE, || {
        recv(control, &mut [0u8; 1], RecvFlags::PEEK)
            .map(|_| ())
            .map_err(io::Error::from)
    });
    tokio::select! {
        marker = client.read_u8() => {
            if marker? != READY {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "Invalid Uzu worker acknowledgement"));
            }
        }
        closed = disconnected => {
            closed?;
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "Uzu worker disconnected"));
        }
    }
    drop(server);
    Ok(client)
}

pub(super) async fn accept(control: &UnixStream) -> io::Result<Option<UnixStream>> {
    control
        .async_io(Interest::READABLE, || {
            let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
            let mut ancillary = RecvAncillaryBuffer::new(&mut space);
            let mut tag = [0u8; 1];
            let message = recvmsg(
                control,
                &mut [IoSliceMut::new(&mut tag)],
                &mut ancillary,
                RecvFlags::empty(),
            )?;
            if message.bytes == 0 {
                return Ok(None);
            }
            for item in ancillary.drain() {
                if let RecvAncillaryMessage::ScmRights(mut fds) = item
                    && let Some(socket) = fds.next()
                {
                    rustix::io::fcntl_setfd(&socket, rustix::io::FdFlags::CLOEXEC)?;
                    return nonblocking(StdStream::from(socket)).map(Some);
                }
            }
            Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Missing Uzu request socket",
            ))
        })
        .await
}
