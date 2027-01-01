use super::*;
use syntra_host::proto::ZCodeHistory;
use syntra_providers::history::zcode;

impl Roots {
    fn zcode_request(&self, port: &dyn WorkPort, cancel: &Cancellation, query: ZCodeHistory) -> Result<Vec<u8>> {
        cancel.check()?;
        let request = Request::ZCodeHistory { launcher: self.launcher.clone(), query };
        let Reply::Bytes { bytes, total } = port.request(&self.root.target, request, cancel)? else { return Err(Error::InvalidData) };
        if bytes.0.len() as u64 != total || bytes.0.len() > syntra_host::proto::MAX_FRAME {
            return Err(Error::InvalidData);
        }
        Ok(bytes.0)
    }

    pub(super) fn zcode_listing(&self, port: &dyn WorkPort, cancel: &Cancellation, id: Option<&str>) -> Result<Listing> {
        let bytes = self.zcode_request(port, cancel, ZCodeHistory::List { id: id.map(str::to_owned) })?;
        zcode::listing(&self.root, self.profile, &bytes).map_err(parse_error)
    }

    pub(super) fn zcode_load(&self, port: &dyn WorkPort, cancel: &Cancellation, row: &Preview) -> Result<(Archive, ImportStamp)> {
        let id = row.source.session.as_str();
        let relative = self.format.suffix(id);
        if row.source.profile != self.profile || row.provider != ProviderKind::ZCode || row.file != self.file(&relative) {
            return Err(Error::TargetMismatch);
        }
        let mut parser = zcode::parser(row);
        let mut after = None;
        let mut limit = 64;
        let mut total = 0;
        let mut pages = 0;
        let mut hash = Sha256::new();
        loop {
            let query = ZCodeHistory::Messages { id: id.into(), after: after.clone(), limit };
            let bytes = match self.zcode_request(port, cancel, query) {
                Err(Error::Host(error)) if error.kind == HostErrorKind::TooLarge && limit > 1 => {
                    limit /= 2;
                    continue;
                }
                result => result?,
            };
            total += bytes.len();
            pages += 1;
            if total > 32 << 20 || pages > 128 {
                return Err(Error::TooLarge);
            }
            hash.update(&bytes);
            after = parser.zcode_page(&bytes, limit).map_err(parse_error)?;
            if after.is_none() {
                break;
            }
        }
        let current = self.zcode_listing(port, cancel, Some(id))?;
        let [verified] = current.rows.as_slice() else { return Err(Error::InvalidData) };
        if verified.source != row.source || verified.at_ms != row.at_ms || verified.last_activity_ms != row.last_activity_ms || verified.title != row.title {
            return Err(Error::Busy);
        }
        let mut archive = parser.import().map_err(parse_error)?;
        self.filter_attachments(port, cancel, &mut archive, &mut 0)?;
        let stamp =
            ImportStamp { relative, size: total as u64, modified_ms: row.last_activity_ms, digest: hash.finalize().into(), record_digest: Some(lineage::record_digest(&archive.records)), records: archive.records.len(), recovered: false, grouped: false, account: None };
        Ok((archive, stamp))
    }
}
