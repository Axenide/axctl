//! Wire types for the axctl daemon protocol.
//!
//! The daemon and its clients exchange newline-delimited JSON values over a
//! Unix socket. Requests/results follow the shapes the Go implementation
//! (`pkg/server`) has always emitted; this crate pins them so the Rust
//! rewrite stays byte-compatible with existing consumers.

use std::io::{self, Read};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use serde_json::ser::{CharEscape, Formatter};
use serde_json::value::RawValue;

/// Maximum request size accepted by the daemon (24 MiB, mirroring
/// `maxRequestBytes` in the Go server).
pub const MAX_REQUEST_BYTES: usize = 24 << 20;

pub const ERR_METHOD_NOT_FOUND: &str = "method not found";
pub const ERR_NO_COMPOSITOR: &str = "no supported compositor is available";
pub const ERR_NOT_SUPPORTED: &str = "feature not supported on this compositor";
pub const ERR_REQUEST_TOO_LARGE: &str = "IPC request is too large";
pub const RESULT_OK: &str = "ok";
pub const RESULT_SUBSCRIBED: &str = "subscribed";

fn is_empty_error(error: &str) -> bool {
    error.is_empty()
}

/// One request read from a client connection.
///
/// `id` is echoed back verbatim (number, string, or null); `params` keeps
/// the raw JSON so category handlers decode their own field shapes.
/// `params` is nested so absent (`None`) and explicit JSON null
/// (`Some(None)`) stay distinct, matching Go's `json.RawMessage`
/// (`len(raw) == 0` only when the field is omitted).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Request {
    #[serde(default)]
    pub id: Value,
    #[serde(default)]
    pub method: String,
    #[serde(default, deserialize_with = "de_params")]
    pub params: Option<Option<Box<RawValue>>>,
}

fn de_params<'de, D>(deserializer: D) -> Result<Option<Option<Box<RawValue>>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::{self, Visitor};

    struct ParamsVisitor;

    impl<'de> Visitor<'de> for ParamsVisitor {
        type Value = Option<Option<Box<RawValue>>>;

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("any JSON value")
        }

        fn visit_none<E>(self) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            Ok(Some(None))
        }

        fn visit_unit<E>(self) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            Ok(Some(None))
        }

        fn visit_some<D2>(self, deserializer: D2) -> Result<Self::Value, D2::Error>
        where
            D2: serde::Deserializer<'de>,
        {
            let raw = Box::<RawValue>::deserialize(deserializer)?;
            Ok(Some(Some(raw)))
        }
    }

    deserializer.deserialize_option(ParamsVisitor)
}

impl Request {
    pub fn new(id: Value, method: impl Into<String>, params: Value) -> Self {
        let raw = RawValue::from_string(params.to_string()).expect("serialized JSON is raw");
        Self {
            id,
            method: method.into(),
            params: Some(Some(raw)),
        }
    }

    pub fn params_raw(&self) -> Option<&RawValue> {
        self.params.as_ref().and_then(|params| params.as_deref())
    }

    pub fn params_is_explicit_null(&self) -> bool {
        matches!(self.params, Some(None))
    }
}

/// One response written to a client connection. `result` is omitted when
/// absent and `error` when empty, matching Go's `omitempty` encoding.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Response {
    pub id: Value,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub result: Option<Box<RawValue>>,
    #[serde(skip_serializing_if = "is_empty_error", default)]
    pub error: String,
}

impl Response {
    pub fn ok(id: Value) -> Self {
        Self {
            id,
            result: Some(raw_value(&RESULT_OK)),
            error: String::new(),
        }
    }

    pub fn result(id: Value, result: Value) -> Self {
        Self::result_raw(id, raw_value(&result))
    }

    /// Builds a response from already-encoded result JSON, preserving
    /// struct field order byte-for-byte.
    pub fn result_raw(id: Value, raw: Box<RawValue>) -> Self {
        Self {
            id,
            result: Some(raw),
            error: String::new(),
        }
    }

    pub fn error(id: Value, error: impl Into<String>) -> Self {
        Self {
            id,
            result: None,
            error: error.into(),
        }
    }

    /// Mirrors the Go dispatch loop: an unhandled method answers
    /// "method not found" *alongside* a `"ok"` result (the Go loop sets
    /// the default result before noticing the error field), a handler
    /// error answers its message alone, a nil result answers "ok",
    /// anything else is the result itself.
    pub fn from_outcome(
        id: Value,
        handled: bool,
        result: Option<Box<RawValue>>,
        error: Option<String>,
    ) -> Self {
        if !handled {
            return Self {
                id,
                result: Some(raw_value(&RESULT_OK)),
                error: ERR_METHOD_NOT_FOUND.to_string(),
            };
        }
        if let Some(error) = error {
            return Self::error(id, error);
        }
        match result {
            Some(result) => Self::result_raw(id, result),
            None => Self::ok(id),
        }
    }
}

/// One server-pushed notification (`State.Dump` right after subscribing,
/// then `Event.*` broadcasts). `params` and `state` are independent: state
/// broadcasts never carry compositor events outside `State.Dump` state,
/// standalone events never carry a state dump.
///
/// Both payloads are raw JSON so struct field order survives encoding
/// byte-for-byte (a `serde_json::Value` round trip would sort keys).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Notification {
    pub jsonrpc: String,
    pub method: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub params: Option<Box<RawValue>>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub state: Option<Box<RawValue>>,
}

pub fn raw_value<T: Serialize + ?Sized>(value: &T) -> Box<RawValue> {
    let bytes = to_bytes(value).expect("value serializes");
    RawValue::from_string(String::from_utf8(bytes).unwrap()).expect("serialized JSON is raw")
}

impl Notification {
    pub fn new(method: impl Into<String>, params: Option<Value>, state: Option<Value>) -> Self {
        Self {
            jsonrpc: "2.0".to_string(),
            method: method.into(),
            params: params.map(|v| raw_value(&v)),
            state: state.map(|v| raw_value(&v)),
        }
    }

    /// Builds a notification whose payloads serialize directly from
    /// typed values, preserving Go struct field order.
    pub fn from_serializable<P: Serialize + ?Sized, S: Serialize + ?Sized>(
        method: impl Into<String>,
        params: Option<&P>,
        state: Option<&S>,
    ) -> Self {
        Self {
            jsonrpc: "2.0".to_string(),
            method: method.into(),
            params: params.map(raw_value),
            state: state.map(raw_value),
        }
    }

    pub fn standalone(method: impl Into<String>, params: Value) -> Self {
        Self::new(method, Some(params), None)
    }
}

struct GoFormatter;

impl Formatter for GoFormatter {
    fn write_string_fragment<W>(&mut self, writer: &mut W, fragment: &str) -> io::Result<()>
    where
        W: ?Sized + io::Write,
    {
        let bytes = fragment.as_bytes();
        let mut start = 0;
        let mut i = 0;
        while i < bytes.len() {
            let escape: Option<&[u8]> = match bytes[i] {
                b'<' => Some(br"\u003c"),
                b'>' => Some(br"\u003e"),
                b'&' => Some(br"\u0026"),
                0xe2 if bytes.get(i..i + 3) == Some("\u{2028}".as_bytes()) => Some(br"\u2028"),
                0xe2 if bytes.get(i..i + 3) == Some("\u{2029}".as_bytes()) => Some(br"\u2029"),
                _ => None,
            };
            if let Some(escape) = escape {
                writer.write_all(&bytes[start..i])?;
                writer.write_all(escape)?;
                i += if bytes[i] == 0xe2 { 3 } else { 1 };
                start = i;
            } else {
                i += 1;
            }
        }
        writer.write_all(&bytes[start..])
    }

    fn write_f64<W>(&mut self, writer: &mut W, value: f64) -> io::Result<()>
    where
        W: ?Sized + io::Write,
    {
        if value.is_finite() && value.fract() == 0.0 {
            if value >= -9223372036854775808.0 && value < 9223372036854775808.0 {
                return writer.write_all(format!("{}", value as i64).as_bytes());
            }
            if value >= 9223372036854775808.0 && value < 18446744073709551616.0 {
                return writer.write_all(format!("{}", value as u64).as_bytes());
            }
        }
        match serde_json::Number::from_f64(value) {
            Some(number) => writer.write_all(number.to_string().as_bytes()),
            None => writer.write_all(b"null"),
        }
    }

    fn write_char_escape<W>(&mut self, writer: &mut W, char_escape: CharEscape) -> io::Result<()>
    where
        W: ?Sized + io::Write,
    {
        match char_escape {
            CharEscape::Backspace => writer.write_all(br"\b"),
            CharEscape::FormFeed => writer.write_all(br"\f"),
            CharEscape::Quote => writer.write_all(br#"\""#),
            CharEscape::ReverseSolidus => writer.write_all(br"\\"),
            CharEscape::Solidus => writer.write_all(b"/"),
            CharEscape::LineFeed => writer.write_all(br"\n"),
            CharEscape::CarriageReturn => writer.write_all(br"\r"),
            CharEscape::Tab => writer.write_all(br"\t"),
            CharEscape::AsciiControl(byte) => writer.write_all(format!("\\u{byte:04x}").as_bytes()),
        }
    }
}

/// Builds a JSON number for a float the way Go marshals `float64`:
/// integral values become integers (`60`, not `60.0`).
pub fn f64_value(v: f64) -> Value {
    if v.fract() == 0.0 && v.abs() <= 9.0e15 {
        Value::from(v as i64)
    } else {
        serde_json::Number::from_f64(v).map_or(Value::Null, Value::Number)
    }
}

/// Serializes a value the way Go's `encoding/json` does, including HTML
/// escaping of `<`, `>` and `&`, so raw output bytes match the Go daemon.
pub fn to_bytes<T: Serialize + ?Sized>(value: &T) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut ser = serde_json::Serializer::with_formatter(&mut out, GoFormatter);
    value.serialize(&mut ser)?;
    Ok(out)
}

/// Serializes a value plus the trailing newline framing.
pub fn to_line<T: Serialize + ?Sized>(value: &T) -> io::Result<Vec<u8>> {
    let mut out = to_bytes(value)?;
    out.push(b'\n');
    Ok(out)
}

/// Reader that caps how many bytes one JSON value may span, mirroring the
/// Go server's per-request limit. Call [`reset`](Self::reset) before each
/// value.
pub struct LimitedReader<R> {
    inner: R,
    remaining: usize,
    exceeded: bool,
}

#[derive(Debug)]
pub enum ReadValueError {
    TooLarge,
    Io(io::Error),
    Json(serde_json::Error),
}

impl std::fmt::Display for ReadValueError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLarge => write!(f, "{ERR_REQUEST_TOO_LARGE}"),
            Self::Io(err) => write!(f, "{err}"),
            Self::Json(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for ReadValueError {}

impl From<io::Error> for ReadValueError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

impl<R: Read> LimitedReader<R> {
    pub fn new(inner: R, limit: usize) -> Self {
        Self {
            inner,
            remaining: limit,
            exceeded: false,
        }
    }

    pub fn reset(&mut self, limit: usize) {
        self.remaining = limit;
        self.exceeded = false;
    }

    pub fn exceeded(&self) -> bool {
        self.exceeded
    }

    pub fn inner(&mut self) -> &mut R {
        &mut self.inner
    }
}

impl<R: Read> Read for LimitedReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.remaining == 0 {
            self.exceeded = true;
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                ERR_REQUEST_TOO_LARGE,
            ));
        }
        let cap = self.remaining.min(buf.len());
        let n = self.inner.read(&mut buf[..cap])?;
        self.remaining -= n;
        Ok(n)
    }
}

/// Reads exactly one JSON value from the stream, without requiring a
/// newline terminator (the Go decoder returns as soon as a value is
/// complete). Returns `Ok(None)` on clean end of stream.
pub fn read_value<R: Read>(reader: &mut LimitedReader<R>) -> Result<Option<Value>, ReadValueError> {
    let mut stream = serde_json::Deserializer::from_reader(&mut *reader).into_iter::<Value>();
    match stream.next() {
        Some(Ok(value)) => Ok(Some(value)),
        Some(Err(err)) => {
            if reader.exceeded() {
                return Err(ReadValueError::TooLarge);
            }
            if err.is_eof() {
                return Ok(None);
            }
            Err(ReadValueError::Json(err))
        }
        None => Ok(None),
    }
}

/// Reads exactly one raw JSON value from a buffered stream and returns
/// its source text (trimmed of surrounding whitespace). Unlike
/// [`read_value`] this preserves key order and number formatting, which
/// the `subscribe` client needs to forward notifications byte-for-byte.
/// Objects and arrays are scanned structurally (strings and escapes
/// honored); scalars end at the first delimiter.
pub fn read_raw_value<R: io::BufRead>(reader: &mut R) -> io::Result<Option<String>> {
    let mut out = Vec::new();
    // Skip leading whitespace.
    let first = loop {
        let buf = reader.fill_buf()?;
        if buf.is_empty() {
            return Ok(None);
        }
        match buf
            .iter()
            .position(|b| !matches!(b, b' ' | b'\t' | b'\n' | b'\r'))
        {
            Some(pos) => {
                let byte = buf[pos];
                reader.consume(pos + 1);
                break byte;
            }
            None => {
                let n = buf.len();
                reader.consume(n);
            }
        }
    };
    out.push(first);
    match first {
        b'{' | b'[' => {
            let mut depth: i32 = 1;
            let mut in_string = false;
            let mut escaped = false;
            while depth > 0 {
                let buf = reader.fill_buf()?;
                if buf.is_empty() {
                    break;
                }
                let mut consumed = 0;
                for &byte in buf.iter() {
                    consumed += 1;
                    out.push(byte);
                    if in_string {
                        if escaped {
                            escaped = false;
                        } else if byte == b'\\' {
                            escaped = true;
                        } else if byte == b'"' {
                            in_string = false;
                        }
                        continue;
                    }
                    match byte {
                        b'"' => in_string = true,
                        b'{' | b'[' => depth += 1,
                        b'}' | b']' => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                reader.consume(consumed);
            }
            Ok(Some(String::from_utf8_lossy(&out).into_owned()))
        }
        b'"' => {
            let mut escaped = false;
            loop {
                let buf = reader.fill_buf()?;
                if buf.is_empty() {
                    break;
                }
                let mut consumed = 0;
                let mut done = false;
                for &byte in buf.iter() {
                    consumed += 1;
                    out.push(byte);
                    if escaped {
                        escaped = false;
                    } else if byte == b'\\' {
                        escaped = true;
                    } else if byte == b'"' {
                        done = true;
                        break;
                    }
                }
                reader.consume(consumed);
                if done {
                    break;
                }
            }
            Ok(Some(String::from_utf8_lossy(&out).into_owned()))
        }
        _ => {
            // Scalar: read until whitespace or a structural delimiter.
            loop {
                let buf = reader.fill_buf()?;
                if buf.is_empty() {
                    break;
                }
                let end = buf
                    .iter()
                    .position(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\r' | b',' | b']' | b'}'));
                match end {
                    Some(pos) => {
                        out.extend_from_slice(&buf[..pos]);
                        reader.consume(pos);
                        break;
                    }
                    None => {
                        let n = buf.len();
                        out.extend_from_slice(buf);
                        reader.consume(n);
                    }
                }
            }
            Ok(Some(String::from_utf8_lossy(&out).into_owned()))
        }
    }
}

/// Writes one framed value to a writer.
pub fn write_value<W: io::Write, T: Serialize + ?Sized>(
    writer: &mut W,
    value: &T,
) -> io::Result<()> {
    writer.write_all(&to_line(value)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn text(bytes: &[u8]) -> String {
        String::from_utf8(bytes.to_vec()).unwrap()
    }

    #[test]
    fn response_ok_omits_error_and_uses_ok_result() {
        let line = to_line(&Response::ok(Value::from(1))).unwrap();
        assert_eq!(text(&line), "{\"id\":1,\"result\":\"ok\"}\n");
    }

    #[test]
    fn response_error_omits_result() {
        let line = to_line(&Response::error(Value::from(1), ERR_METHOD_NOT_FOUND)).unwrap();
        assert_eq!(text(&line), "{\"id\":1,\"error\":\"method not found\"}\n");
    }

    #[test]
    fn outcome_helper_matches_go_dispatch_loop() {
        assert_eq!(
            text(&to_line(&Response::from_outcome(Value::from(1), false, None, None)).unwrap()),
            "{\"id\":1,\"result\":\"ok\",\"error\":\"method not found\"}\n"
        );
        assert_eq!(
            text(
                &to_line(&Response::from_outcome(
                    Value::from(1),
                    true,
                    None,
                    Some("nope".into())
                ))
                .unwrap()
            ),
            "{\"id\":1,\"error\":\"nope\"}\n"
        );
        assert_eq!(
            text(&to_line(&Response::from_outcome(Value::from(1), true, None, None)).unwrap()),
            "{\"id\":1,\"result\":\"ok\"}\n"
        );
    }

    #[test]
    fn request_decodes_without_params_and_with_string_id() {
        let req: Request = serde_json::from_str(r#"{"id":"abc","method":"Window.List"}"#).unwrap();
        assert_eq!(req.id, Value::String("abc".to_string()));
        assert_eq!(req.method, "Window.List");
        assert!(req.params.is_none());
        assert!(req.params_raw().is_none());
        assert!(!req.params_is_explicit_null());

        let req: Request =
            serde_json::from_str(r#"{"id":1,"method":"Window.Focus","params":{"id":"0x1"}}"#)
                .unwrap();
        assert_eq!(req.params.unwrap().unwrap().get(), r#"{"id":"0x1"}"#);

        let req: Request =
            serde_json::from_str(r#"{"id":1,"method":"Window.Focus","params":null}"#).unwrap();
        assert!(matches!(req.params, Some(None)));
        assert!(req.params_is_explicit_null());
        assert!(req.params_raw().is_none());
    }

    #[test]
    fn request_round_trips_field_order() {
        let req = Request::new(Value::from(1), "Window.List", serde_json::json!({}));
        assert_eq!(
            text(&to_bytes(&req).unwrap()),
            r#"{"id":1,"method":"Window.List","params":{}}"#
        );
    }

    #[test]
    fn notification_omits_absent_params_and_state() {
        let bare = Notification::new("State.Dump", None, Some(serde_json::json!({"windows": []})));
        assert_eq!(
            text(&to_line(&bare).unwrap()),
            "{\"jsonrpc\":\"2.0\",\"method\":\"State.Dump\",\"state\":{\"windows\":[]}}\n"
        );
        let standalone =
            Notification::standalone("Event.BrightnessChanged", serde_json::json!({"value": 0.5}));
        assert_eq!(
            text(&to_line(&standalone).unwrap()),
            "{\"jsonrpc\":\"2.0\",\"method\":\"Event.BrightnessChanged\",\"params\":{\"value\":0.5}}\n"
        );
    }

    #[test]
    fn go_escaping_matches_encoding_json() {
        let line = to_line(&serde_json::json!({"s": "<a>&\u{2028}\u{0008}/"})).unwrap();
        assert_eq!(
            text(&line),
            "{\"s\":\"\\u003ca\\u003e\\u0026\\u2028\\b/\"}\n"
        );
    }

    #[test]
    fn f64_value_matches_go_float_formatting() {
        assert_eq!(f64_value(60.0).to_string(), "60");
        assert_eq!(f64_value(0.5).to_string(), "0.5");
        assert_eq!(f64_value(1.25).to_string(), "1.25");
    }

    #[test]
    fn formatter_writes_integral_f64_as_integer() {
        assert_eq!(text(&to_bytes(&60.0_f64).unwrap()), "60");
        assert_eq!(text(&to_bytes(&0.5_f64).unwrap()), "0.5");
        assert_eq!(
            text(&to_bytes(&serde_json::json!({"v": 60.0})).unwrap()),
            r#"{"v":60}"#
        );
    }

    #[test]
    fn stream_reads_values_without_newline_terminator() {
        let data = Cursor::new(b"{\"id\":1,\"method\":\"Window.List\"}{\"id\":2}".to_vec());
        let mut reader = LimitedReader::new(data, MAX_REQUEST_BYTES);
        let first = read_value(&mut reader).unwrap().unwrap();
        assert_eq!(first["method"], "Window.List");
        reader.reset(MAX_REQUEST_BYTES);
        let second = read_value(&mut reader).unwrap().unwrap();
        assert_eq!(second["id"], 2);
    }

    #[test]
    fn stream_enforces_size_limit() {
        let data = Cursor::new(
            br#"{"id":1,"method":"Window.List","params":{"pad":"aaaaaaaaaa"}}"#.to_vec(),
        );
        let mut reader = LimitedReader::new(data, 16);
        match read_value(&mut reader) {
            Err(ReadValueError::TooLarge) => {}
            other => panic!("expected TooLarge, got {other:?}"),
        }
    }

    #[test]
    fn raw_reader_preserves_bytes_and_values() {
        use std::io::BufReader;
        let data = BufReader::new(Cursor::new(br#"{"b":1,"a":"x}y\"{"}123 {"id":2}"#.to_vec()));
        let mut reader = data;
        assert_eq!(
            read_raw_value(&mut reader).unwrap().unwrap(),
            r#"{"b":1,"a":"x}y\"{"}"#
        );
        assert_eq!(read_raw_value(&mut reader).unwrap().unwrap(), "123");
        assert_eq!(read_raw_value(&mut reader).unwrap().unwrap(), r#"{"id":2}"#);
        assert!(read_raw_value(&mut reader).unwrap().is_none());
    }

    #[test]
    fn stream_returns_none_at_clean_eof() {
        let mut reader = LimitedReader::new(Cursor::new(Vec::new()), MAX_REQUEST_BYTES);
        assert!(read_value(&mut reader).unwrap().is_none());
    }
}
