//! Resumable downloads under the Hugging Face per-blob lock.
use super::{
    cache::io,
    hub::{Asset, Hub},
};
use crate::storage::directory;
use reqwest::{StatusCode, header};
use rustix::fs::{self as at, AtFlags, OFlags};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::os::unix::fs::MetadataExt;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

pub(super) async fn ensure_blob(
    hub: &Hub,
    asset: &Asset,
    blobs: &File,
    progress: impl Fn(u64),
) -> Result<(), String> {
    match directory::file(blobs, asset.sha.as_ref(), OFlags::RDONLY) {
        Ok(existing) => {
            if existing.metadata().map_err(io)?.len() == asset.size
                && checksum(&mut tokio::fs::File::from_std(existing)).await? == asset.sha
            {
                return Ok(());
            }
            at::unlinkat(blobs, &asset.sha, AtFlags::empty()).map_err(|e| io(e.into()))?;
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(io(e)),
    }
    download(hub, asset, blobs, progress).await
}

async fn download(
    hub: &Hub,
    asset: &Asset,
    blobs: &File,
    progress: impl Fn(u64),
) -> Result<(), String> {
    let partial = format!("{}.incomplete", asset.sha);
    let file =
        directory::file(blobs, partial.as_ref(), OFlags::CREATE | OFlags::RDWR).map_err(io)?;
    let identity = at::fstat(&file).map_err(|e| io(e.into()))?;
    let meta = file.metadata().map_err(io)?;
    if meta.nlink() != 1 {
        return Err("Cannot write a multiply linked partial download".into());
    }
    let mut file = tokio::fs::File::from_std(file);
    let mut offset = meta.len();
    if offset > asset.size {
        offset = 0;
        file.set_len(0).await.map_err(io)?;
    }
    if offset < asset.size {
        let mut parts: Vec<_> = asset.file.repo.split('/').collect();
        parts.extend(["resolve", &asset.file.revision]);
        parts.extend(asset.file.name.split('/'));
        let url = hub.url(&parts)?;
        let mut request = hub.client.get(url);
        if offset != 0 {
            request = request.header(header::RANGE, format!("bytes={offset}-"));
        }
        let response = request
            .send()
            .await
            .map_err(|_| "Could not download the model from Hugging Face")?;
        match response.status() {
            StatusCode::OK => offset = 0,
            StatusCode::PARTIAL_CONTENT if valid_range(&response, offset, asset.size) => {}
            StatusCode::PARTIAL_CONTENT | StatusCode::RANGE_NOT_SATISFIABLE => {
                if offset != 0 {
                    at::unlinkat(blobs, &partial, AtFlags::empty()).map_err(|e| io(e.into()))?;
                }
                return Err("Unexpected model byte range. Select the file again to retry.".into());
            }
            status => return Err(format!("Model download failed (HTTP {status})")),
        }
        if offset == 0 {
            file.set_len(0).await.map_err(io)?;
        }
        file.seek(std::io::SeekFrom::Start(offset))
            .await
            .map_err(io)?;
        receive(response, &mut file, offset, asset.size, progress).await?;
    }
    // Re-read the prefix too: an interrupted transfer may have been made by another client.
    file.rewind().await.map_err(io)?;
    if checksum(&mut file).await? != asset.sha {
        at::unlinkat(blobs, &partial, AtFlags::empty()).map_err(|e| io(e.into()))?;
        return Err("Model SHA-256 differs from the Hub metadata".into());
    }
    file.sync_all().await.map_err(io)?;
    let entry = at::statat(blobs, &partial, AtFlags::SYMLINK_NOFOLLOW).map_err(|e| io(e.into()))?;
    if entry.st_ino != identity.st_ino || entry.st_dev != identity.st_dev {
        return Err("Partial download changed during verification".into());
    }
    at::renameat(blobs, partial, blobs, &asset.sha).map_err(|e| io(e.into()))
}

fn valid_range(response: &reqwest::Response, offset: u64, size: u64) -> bool {
    let expected = format!("bytes {offset}-{}/{size}", size - 1);
    response
        .headers()
        .get(header::CONTENT_RANGE)
        .and_then(|h| h.to_str().ok())
        == Some(&expected)
}

async fn receive(
    mut response: reqwest::Response,
    output: &mut tokio::fs::File,
    mut received: u64,
    size: u64,
    progress: impl Fn(u64),
) -> Result<(), String> {
    progress(received);
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "Model download interrupted. Select the file again to resume.")?
    {
        received = received
            .checked_add(chunk.len() as u64)
            .ok_or("Model is too large")?;
        if received > size {
            output.set_len(0).await.map_err(io)?;
            return Err("Model exceeds its declared size".into());
        }
        output.write_all(&chunk).await.map_err(io)?;
        progress(received);
    }
    output.flush().await.map_err(io)?;
    if received != size {
        return Err("Incomplete model download. Select the file again to resume.".into());
    }
    Ok(())
}

async fn checksum(file: &mut tokio::fs::File) -> Result<String, String> {
    let mut hash = Sha256::new();
    let mut buf = vec![0; 256 * 1024];
    loop {
        let count = file.read(&mut buf).await.map_err(io)?;
        if count == 0 {
            break;
        }
        hash.update(&buf[..count]);
    }
    Ok(crate::digest::hex(&hash.finalize()))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "fixture failures should stop the test")]
    use super::super::hub::ModelFile;
    use super::*;
    use axum::{Router, http::HeaderMap, routing::get};

    #[tokio::test]
    async fn gguf_resumes_an_interrupted_transfer_or_restarts_on_full_response() {
        let dir = tempfile::tempdir().unwrap();
        let file = ModelFile::new("example/coder", &"a".repeat(40), "model.gguf").unwrap();
        let data = b"example weights";
        let asset = Asset {
            file,
            size: data.len() as u64,
            sha: crate::digest::sha256_hex(data),
        };
        for partial in [true, false] {
            let server = Router::new().fallback(get(move |headers: HeaderMap| async move {
                assert_eq!(headers[header::RANGE], "bytes=7-");
                if partial {
                    (
                        StatusCode::PARTIAL_CONTENT,
                        [(header::CONTENT_RANGE, "bytes 7-14/15")],
                        &data[7..],
                    )
                } else {
                    (StatusCode::OK, [(header::ACCEPT_RANGES, "none")], &data[..])
                }
            }));
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let hub = Hub::at(
                format!("http://{}", listener.local_addr().unwrap())
                    .parse()
                    .unwrap(),
            )
            .unwrap();
            let handle = tokio::spawn(async move { axum::serve(listener, server).await.unwrap() });
            let target = dir.path().join(&asset.sha);
            std::fs::write(target.with_extension("incomplete"), &data[..7]).unwrap();
            download(&hub, &asset, &File::open(dir.path()).unwrap(), |_| ())
                .await
                .unwrap();
            assert_eq!(std::fs::read(target).unwrap(), data);
            handle.abort();
        }
    }
}
