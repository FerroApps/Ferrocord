//! Picking a file to upload from the server pages.

use crate::i18n::{tr, trf};

/// A picked file. `Debug` shows neither its name nor its contents.
#[derive(Clone)]
pub struct PickedFile {
    /// File name without the extension.
    pub stem: String,
    pub bytes: Vec<u8>,
}

impl std::fmt::Debug for PickedFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PickedFile({} bytes)", self.bytes.len())
    }
}

/// File dialog: the file, why it was refused, or `None` when cancelled.
pub(super) async fn pick_file(
    title: &'static str,
    extensions: &'static [&'static str],
    max: usize,
) -> Option<Result<PickedFile, String>> {
    let picked = rfd::AsyncFileDialog::new()
        .set_title(title)
        .add_filter(tr("Images"), extensions)
        .pick_file()
        .await?;
    let path = picked.path().to_path_buf();
    let too_big = || {
        trf(
            tr("That file is too large ({kb} KB at most)."),
            &[("kb", &(max / 1024))],
        )
    };
    if tokio::fs::metadata(&path)
        .await
        .is_ok_and(|m| m.len() > max as u64)
    {
        return Some(Err(too_big()));
    }
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    Some(match tokio::fs::read(&path).await {
        Ok(bytes) if bytes.len() <= max => Ok(PickedFile { stem, bytes }),
        Ok(_) => Err(too_big()),
        Err(_) => Err(tr("That file could not be read.").to_owned()),
    })
}
