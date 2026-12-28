use std::{hint::black_box, time::Instant};
use syntra_core::{ids::NativeId, transcript::Body};

#[test]
#[ignore]
fn formats() {
    let bodies: Vec<_> = [1, 8, 64].map(|n| Body::Assistant { key: NativeId::from("m1"), text: "Слово и текст with spaces\n".repeat(n), complete: true, summary: None, duration_ms: None }).into();
    for json in [true, false] {
        let start = Instant::now();
        let mut size = 0;
        for _ in 0..10000 {
            for body in black_box(&bodies) {
                let bytes = if json { serde_json::to_vec(body).unwrap() } else { postcard::to_stdvec(body).unwrap() };
                size += bytes.len();
                let decoded: Body = if json { serde_json::from_slice(&bytes).unwrap() } else { postcard::from_bytes(&bytes).unwrap() };
                assert_eq!(&decoded, body);
            }
        }
        println!("json={json} bytes={size} roundtrip={:?}", start.elapsed());
    }
    for config in ["content='', contentless_delete=1", "content='bodies'"] {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        let external = config.starts_with("content='b");
        db.execute_batch(&format!("CREATE VIRTUAL TABLE idx USING fts5(text,detail=none,{config});")).unwrap();
        let start = Instant::now();
        let source = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<10000) SELECT 'Русский текст example test history line of a long message '||i FROM n";
        if external {
            db.execute_batch(&format!("BEGIN; CREATE TABLE bodies(text); INSERT INTO bodies {source}; INSERT INTO idx(rowid,text) SELECT rowid,text FROM bodies; COMMIT;")).unwrap();
        } else {
            db.execute_batch(&format!("INSERT INTO idx(text) {source}")).unwrap();
        }
        let pages: i64 = db.query_row("PRAGMA page_count", [], |row| row.get(0)).unwrap();
        println!("{config} pages={pages} write={:?}", start.elapsed());
    }
}
