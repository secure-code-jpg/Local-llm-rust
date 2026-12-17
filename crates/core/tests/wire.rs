use local_llm_core::{Action, Transfer, Worker, wire};
use std::{borrow::Cow, io::ErrorKind};

fn frame(body: &[u8]) -> Vec<u8> {
    let mut bytes = (body.len() as u32).to_be_bytes().to_vec();
    bytes.extend_from_slice(body);
    bytes
}

#[test]
fn reject_wrong_pipe_version_schema_and_lengths() {
    let mut buf = vec![0; wire::PROMPT];
    let mut output = [0; 100];
    let encoded = wire::encode(&Transfer::Failed, &mut output).unwrap();
    assert!(wire::read::<Worker>(encoded, &mut buf).is_err());
    assert!(matches!(
        wire::read::<Transfer>(encoded, &mut buf),
        Ok(Transfer::Failed)
    ));
    for invalid in [
        frame(br#"{"V2":["Ui","Stop"]}"#),
        frame(br#"{"V1":["Ui",{"Send":{"model":"fast","prompt":"test","extra":0}}]}"#),
        frame(br#"{"V1":["Ui",{"Send":{"model":"fast","prompt":"a","prompt":"b"}}]}"#),
        frame(br#"{"V1":["Ui","Ready"]}"#),
        frame(b"\xff"),
        frame(b""),
        vec![0, 0, 0, 5, 1],
    ] {
        assert!(wire::read::<Action>(invalid.as_slice(), &mut buf).is_err());
    }
    let header = u32::MAX.to_be_bytes();
    assert!(
        matches!(wire::read::<Action>(&header[..], &mut buf), Err(e) if e.kind() == ErrorKind::InvalidData)
    );
}

#[test]
fn token_limit_is_in_utf8_bytes_and_plain_text_is_borrowed() {
    let mut buf = vec![0; wire::CONTROL];
    for count in [wire::TOKEN / 2, wire::TOKEN / 2 + 1] {
        let text = "é".repeat(count);
        let payload = format!(r#"{{"V1":["Inference",{{"Token":{{"turn":1,"text":"{text}"}}}}]}}"#);
        let bytes = frame(payload.as_bytes());
        let result = wire::read::<Worker>(bytes.as_slice(), &mut buf);
        if text.len() == wire::TOKEN {
            assert!(
                matches!(result, Ok(Worker::Token { text: Cow::Borrowed(t), .. }) if t == text)
            );
        } else {
            assert!(result.is_err());
        }
    }
}
