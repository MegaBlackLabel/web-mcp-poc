use nm_host::{check_origin, read_frame, write_frame, MAX_TO_CHROME};
use std::io::Cursor;

#[test]
fn round_trips_a_frame() {
    let mut buf = Vec::new();
    write_frame(&mut buf, br#"{"hello":1}"#).unwrap();
    assert_eq!(&buf[..4], &(11u32).to_le_bytes());

    let mut cur = Cursor::new(buf);
    let body = read_frame(&mut cur).unwrap().expect("one frame");
    assert_eq!(body, br#"{"hello":1}"#);
    assert!(read_frame(&mut cur).unwrap().is_none(), "clean EOF");
}

#[test]
fn reads_back_to_back_frames() {
    let mut buf = Vec::new();
    write_frame(&mut buf, b"one").unwrap();
    write_frame(&mut buf, b"two").unwrap();

    let mut cur = Cursor::new(buf);
    assert_eq!(read_frame(&mut cur).unwrap().unwrap(), b"one");
    assert_eq!(read_frame(&mut cur).unwrap().unwrap(), b"two");
    assert!(read_frame(&mut cur).unwrap().is_none());
}

#[test]
fn rejects_a_truncated_body() {
    let mut buf = Vec::new();
    buf.extend_from_slice(&10u32.to_le_bytes());
    buf.extend_from_slice(b"abc");

    let mut cur = Cursor::new(buf);
    assert!(read_frame(&mut cur).is_err());
}

#[test]
fn rejects_an_empty_prefix() {
    let mut cur = Cursor::new(Vec::new());
    assert!(read_frame(&mut cur).unwrap().is_none());
}

#[test]
fn rejects_a_body_over_the_chrome_limit() {
    let body = vec![b'x'; MAX_TO_CHROME + 1];
    let mut buf = Vec::new();
    assert!(write_frame(&mut buf, &body).is_err());
}

#[test]
fn accepts_a_body_exactly_at_the_chrome_limit() {
    let body = vec![b'x'; MAX_TO_CHROME];
    let mut buf = Vec::new();
    write_frame(&mut buf, &body).unwrap();
    assert_eq!(buf.len(), 4 + MAX_TO_CHROME);
}

#[test]
fn accepts_the_extension_origin() {
    let ids = vec!["abc".to_string()];
    assert!(check_origin(Some("chrome-extension://abc/"), &ids).is_ok());
}

#[test]
fn rejects_a_foreign_origin() {
    let ids = vec!["abc".to_string()];
    assert!(check_origin(Some("chrome-extension://other/"), &ids).is_err());
    assert!(check_origin(None, &ids).is_err());
    assert!(check_origin(Some("https://evil.example/"), &ids).is_err());
}
