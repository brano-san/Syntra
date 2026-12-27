use super::*;

#[test]
fn export_reports_the_correct_kind_without_the_raw_system_message() {
    for (kind, expected) in [
        (ErrorKind::PermissionDenied, ExportResult::Denied),
        (ErrorKind::ReadOnlyFilesystem, ExportResult::Denied),
        (ErrorKind::StorageFull, ExportResult::DiskFull),
        (ErrorKind::QuotaExceeded, ExportResult::DiskFull),
        (ErrorKind::NotFound, ExportResult::MissingDirectory),
        (ErrorKind::NotADirectory, ExportResult::MissingDirectory),
        (ErrorKind::InvalidFilename, ExportResult::InvalidPath),
    ] {
        let error = ExportFailure::from(io::Error::new(kind, "private-token"));
        assert_eq!(error.result(), expected);
    }
    assert_eq!(ExportFailure::from(syntra_store::Error::Busy).result(), ExportResult::Busy);
    assert_eq!(ExportFailure::from(syntra_store::Error::Missing).result(), ExportResult::HistoryRead);
}
