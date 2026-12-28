use crate::*;
use sha2::{Digest, Sha256};
use syntra_core::{event::ImageSource, ids::NativeId, target::TargetPath, transcript::Body};

pub struct ImageData {
    pub original: Arc<[u8]>,
    pub preview: Option<ImagePreview>,
}

pub struct ImagePreview {
    pub bytes: Vec<u8>,
    pub original_size: (u32, u32),
}

pub enum StoredImage {
    Bytes { bytes: Vec<u8>, original_size: Option<(u32, u32)> },
    Recover { root: TargetPath, path: String, at_ms: i64 },
    Failed(String),
}

pub struct ImageOrigin {
    pub root: TargetPath,
    pub path: Option<String>,
    pub at_ms: i64,
}

fn legacy(key: &NativeId) -> Option<i64> {
    key.as_str().strip_prefix("legacy/")?.split_once('/')?.0.parse().ok()
}

pub fn save(db: &Connection, session: SessionId, key: &NativeId, data: std::result::Result<ImageData, String>) -> Result<()> {
    revision(db, session)?;
    if db.prepare_cached("SELECT 1 FROM session_images WHERE session=? AND image=? AND digest IS NOT NULL")?.exists((session.0, key.as_str()))? {
        return Ok(());
    }
    let owner = legacy(key);
    if let Some(owner) = owner {
        if !db.prepare_cached("SELECT 1 FROM blocks WHERE id=? AND session=?")?.exists((owner, session.0))? {
            return Err(Error::Missing);
        }
    }
    let (digest, failure) = match data {
        Ok(data) => {
            if data.original.is_empty() || data.original.len() > 64 << 20 || data.preview.as_ref().is_some_and(|p| p.bytes.len() > PAGE_LIMIT) {
                return Err(Error::TooLarge);
            }
            let digest: [u8; 32] = Sha256::digest(&data.original).into();
            let preview = data.preview.as_ref();
            db.prepare_cached(
                "INSERT INTO image_blobs(digest,original,preview,width,height) VALUES(?,?,?,?,?)
                ON CONFLICT(digest) DO UPDATE SET preview=excluded.preview,width=excluded.width,height=excluded.height
                WHERE preview IS NULL AND excluded.preview IS NOT NULL",
            )?
            .execute((digest.as_slice(), data.original.as_ref(), preview.map(|p| &p.bytes), preview.map(|p| p.original_size.0), preview.map(|p| p.original_size.1)))?;
            (Some(digest), None)
        }
        Err(message) => (None, Some(message)),
    };
    db.prepare_cached(
        "INSERT INTO session_images(session,image,owner,digest,failure) VALUES(?,?,?,?,?)
        ON CONFLICT(session,image) DO UPDATE SET digest=excluded.digest,failure=excluded.failure WHERE digest IS NULL",
    )?
    .execute((session.0, key.as_str(), owner, digest.as_ref().map(|d| d.as_slice()), failure))?;
    Ok(())
}

pub fn bind(db: &Connection, session: SessionId, owner: i64, body: &Body) -> Result<()> {
    let link = |source: &ImageSource| -> Result<()> {
        if let ImageSource::Stored { session: expected, key, .. } = source {
            if *expected != session
                || db
                    .prepare_cached(
                        "INSERT INTO session_images(session,image,owner) VALUES(?,?,?)
                ON CONFLICT(session,image) DO UPDATE SET owner=excluded.owner WHERE owner IS NULL OR owner=excluded.owner",
                    )?
                    .execute((session.0, key.as_str(), owner))?
                    == 0
            {
                return Err(Error::InvalidPatch);
            }
        }
        Ok(())
    };
    match body {
        Body::Image { image, .. } => link(image),
        Body::Work(group) => group.images.iter().try_for_each(|v| link(&v.image)),
        _ => Ok(()),
    }
}

pub fn compact(db: &Connection, session: SessionId, key: &NativeId, image: &mut ImageSource) -> Result<()> {
    if let ImageSource::Encoded { bytes, .. } = image {
        let key = NativeId::from(format!("embedded/{}", key.as_str()));
        save(db, session, &key, Ok(ImageData { original: bytes.clone(), preview: None }))?;
        *image = ImageSource::Stored { session, key, path: None };
    }
    Ok(())
}

pub fn scope(session: SessionId, owner: i64, body: &mut Body) {
    let resolve = |index: usize, source: &mut ImageSource| match source {
        ImageSource::Stored { session: current, .. } => *current = session,
        ImageSource::Path(path) => {
            *source = ImageSource::Stored { session, key: format!("legacy/{owner}/{index}").into(), path: Some(std::mem::take(path)) };
        }
        ImageSource::Encoded { .. } => {
            *source = ImageSource::Stored { session, key: format!("payload/{owner}/{index}").into(), path: None };
        }
        _ => {}
    };
    match body {
        Body::Image { image, .. } => resolve(0, image),
        Body::Work(group) => {
            for (i, viewed) in group.images.iter_mut().enumerate() {
                resolve(i, &mut viewed.image);
            }
        }
        _ => {}
    }
}

pub fn read(db: &Connection, session: SessionId, key: &NativeId, preview: bool) -> Result<StoredImage> {
    revision(db, session)?;
    if let Some((owner, index)) = key.as_str().strip_prefix("payload/").and_then(|s| s.split_once('/')) {
        let owner = owner.parse::<i64>().map_err(|_| Error::InvalidData)?;
        let index = index.parse::<usize>().map_err(|_| Error::InvalidData)?;
        let (body, _) = original_block(db, session, owner)?;
        let image = match body {
            Body::Image { image, .. } if index == 0 => image,
            Body::Work(group) => group.images.into_iter().nth(index).ok_or(Error::Missing)?.image,
            _ => return Err(Error::Missing),
        };
        let ImageSource::Encoded { bytes, .. } = image else { return Err(Error::Missing) };
        return Ok(StoredImage::Bytes { bytes: bytes.to_vec(), original_size: None });
    }
    let mut stmt = db.prepare_cached(
        "SELECT CASE WHEN ? AND b.preview IS NOT NULL THEN b.preview ELSE b.original END, b.width,b.height,r.failure,r.owner
         FROM session_images r LEFT JOIN image_blobs b ON b.digest=r.digest WHERE r.session=? AND r.image=?",
    )?;
    let mut rows = stmt.query((preview, session.0, key.as_str()))?;
    let owner = if let Some(row) = rows.next()? {
        if let Some(bytes) = row.get::<_, Option<Vec<u8>>>(0)? {
            let original_size = row.get::<_, Option<u32>>(1)?.zip(row.get(2)?);
            return Ok(StoredImage::Bytes { bytes, original_size });
        }
        if let Some(failure) = row.get(3)? {
            return Ok(StoredImage::Failed(failure));
        }
        row.get(4)?
    } else {
        legacy(key)
    };
    let ImageOrigin { root, path, at_ms } = origin(db, session, key, owner.ok_or(Error::Missing)?)?;
    Ok(StoredImage::Recover { root, path: path.ok_or(Error::Missing)?, at_ms })
}

pub fn missing(db: &Connection, session: SessionId, key: &NativeId) -> Result<ImageOrigin> {
    revision(db, session)?;
    let owner: Option<(Option<i64>, bool)> = db.prepare_cached("SELECT owner,digest IS NOT NULL FROM session_images WHERE session=? AND image=?")?.query_row((session.0, key.as_str()), |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    let owner = match owner {
        Some((_, true)) => return Err(Error::AlreadyBound),
        Some((id, _)) => id,
        None => legacy(key),
    };
    origin(db, session, key, owner.ok_or(Error::Missing)?)
}

fn original_block(db: &Connection, session: SessionId, owner: i64) -> Result<(Body, i64)> {
    let (bytes, at_ms): (Vec<u8>, i64) = db.prepare_cached("SELECT body,at_ms FROM blocks WHERE session=? AND id=?")?.query_row((session.0, owner), |r| Ok((r.get(0)?, r.get(1)?))).optional()?.ok_or(Error::Missing)?;
    Ok((blocks::body(&bytes)?, at_ms))
}

fn origin(db: &Connection, session: SessionId, key: &NativeId, owner: i64) -> Result<ImageOrigin> {
    let (mut content, at_ms) = original_block(db, session, owner)?;
    scope(session, owner, &mut content);
    let resolve = |source, at| match source {
        ImageSource::Stored { key: found, path, .. } if found == *key => Some((path, at)),
        _ => None,
    };
    let (path, at_ms) = match content {
        Body::Image { image, .. } => resolve(image, at_ms),
        Body::Work(group) => group.images.into_iter().find_map(|v| resolve(v.image, v.at_ms)),
        _ => None,
    }
    .ok_or(Error::Missing)?;
    let meta = catalog::metadata(db, session)?;
    Ok(ImageOrigin { root: meta.root, path, at_ms })
}
