//! HTTP.
//!
//! The surface is the subset of `gloo-net`'s builder that
//! `crate::hooks::fetch::api` already speaks - `Request::get(url)`,
//! `.header()`, `.json()`, `.send()`, then `status()` / `ok()` /
//! `text()` / `json()` / `binary()` on the response - so the browser
//! build keeps using `gloo-net` verbatim and the call sites only change
//! which module they import it from.
//!
//! Desktop maps the same surface onto `reqwest`. `multipart_file` is the
//! one method `gloo-net` does not have: the tenant-logo `PUT`
//! needs a `multipart/form-data` body whose boundary the
//! client picks, which is `FormData` in a browser and
//! `reqwest::multipart` on the desktop.

#[cfg(target_arch = "wasm32")]
mod imp {
    // SPEC-3.36.1
    pub use gloo_net::http::{Request, RequestBuilder, Response};
    pub type Error = gloo_net::Error;

    use wasm_bindgen::JsCast;

    /// Attach a single file as a `multipart/form-data` body.
    ///
    /// The `Content-Type` header is deliberately NOT set: the browser
    /// derives it from the `FormData` and appends the boundary. Setting
    /// it by hand omits the boundary and the server cannot split the
    /// body (see the multipart note in `hooks::fetch`).
    pub trait MultipartExt {
        fn multipart_file(
            self,
            file_name: &str,
            mime: &str,
            bytes: &[u8],
        ) -> Result<Request, Error>;
    }

    impl MultipartExt for RequestBuilder {
        fn multipart_file(
            self,
            file_name: &str,
            mime: &str,
            bytes: &[u8],
        ) -> Result<Request, Error> {
            // SPEC-3.36.4, SPEC-3.36.5: no Content-Type here, the browser adds the boundary.
            let array = js_sys::Uint8Array::from(bytes);
            let parts = js_sys::Array::new();
            parts.push(&array.buffer());
            let opts = web_sys::BlobPropertyBag::new();
            opts.set_type(mime);
            let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &opts)
                .map_err(|_| js_error("could not prepare the upload (blob)"))?;
            let form = web_sys::FormData::new()
                .map_err(|_| js_error("could not prepare the upload (form)"))?;
            form.append_with_blob_and_filename("file", &blob, file_name)
                .map_err(|_| js_error("could not prepare the upload (part)"))?;
            self.body(form.unchecked_into::<wasm_bindgen::JsValue>())
        }
    }

    /// `gloo_net::Error` has no "something in the DOM said no" variant,
    /// and the `JsValue` a failed `web_sys` call rejects with carries no
    /// message worth forwarding. Carry our own text instead of dropping
    /// the failure into a generic one.
    fn js_error(what: &str) -> Error {
        gloo_net::Error::GlooError(what.to_string())
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod imp {
    use serde::Serialize;
    use std::sync::OnceLock;

    /// Transport failure. Display is what reaches the toast, so it says
    /// what failed rather than naming a crate.
    #[derive(Debug, Clone)]
    pub struct Error(String);

    impl std::fmt::Display for Error {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(&self.0)
        }
    }

    impl std::error::Error for Error {}

    impl Error {
        fn new(msg: impl std::fmt::Display) -> Self {
            Self(msg.to_string())
        }
    }

    /// One pooled client for the process. Built once; a build failure
    /// (no usable TLS backend, for instance) is kept and returned from
    /// every `send()` rather than panicking the UI thread or being
    /// retried per request.
    // SPEC-3.36.6
    fn client() -> Result<&'static reqwest::Client, Error> {
        static CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
        CLIENT
            .get_or_init(|| {
                reqwest::Client::builder()
                    .build()
                    .map_err(|e| e.to_string())
            })
            .as_ref()
            .map_err(|e| Error(format!("could not start the HTTP client: {e}")))
    }

    enum Body {
        Empty,
        Raw(Vec<u8>),
        Json(Vec<u8>),
        Multipart {
            file_name: String,
            mime: String,
            bytes: Vec<u8>,
        },
    }

    pub struct RequestBuilder {
        method: reqwest::Method,
        url: String,
        headers: Vec<(String, String)>,
    }

    pub struct Request {
        builder: RequestBuilder,
        body: Body,
    }

    /// Builds the `reqwest::Request` `send()` would fire, without
    /// performing any I/O. Split out so a test can inspect the headers
    /// `reqwest` ends up with (the boundary it picks for multipart, the
    /// `Content-Type` this module sets for JSON) without needing a live
    /// server.
    // SPEC-3.36.3, SPEC-3.36.4, SPEC-3.36.5, SPEC-3.36.7
    fn build_reqwest_request(
        client: &reqwest::Client,
        builder: RequestBuilder,
        body: Body,
    ) -> Result<reqwest::Request, Error> {
        let mut req = client.request(builder.method, &builder.url);
        // A JSON or multipart body writes its own `Content-Type`
        // below, and reqwest *appends* headers, so a caller's
        // `.header("Content-Type", ..)` would otherwise go out as a second,
        // conflicting value. The body's own type wins, as it does in the
        // browser build.
        let body_sets_type = matches!(body, Body::Json(_) | Body::Multipart { .. });
        for (k, v) in &builder.headers {
            if body_sets_type && k.eq_ignore_ascii_case("content-type") {
                continue;
            }
            req = req.header(k.as_str(), v.as_str());
        }
        req = match body {
            Body::Empty => req,
            Body::Raw(bytes) => req.body(bytes),
            Body::Json(bytes) => req.header("Content-Type", "application/json").body(bytes),
            Body::Multipart {
                file_name,
                mime,
                bytes,
            } => {
                let part = reqwest::multipart::Part::bytes(bytes)
                    .file_name(file_name)
                    .mime_str(&mime)
                    .map_err(|e| Error::new(format!("could not prepare the upload: {e}")))?;
                // reqwest writes `Content-Type` with the boundary it
                // generated; a caller's own `Content-Type` was skipped
                // above for the same reason the browser path leaves it
                // alone.
                req.multipart(reqwest::multipart::Form::new().part("file", part))
            }
        };
        req.build()
            .map_err(|e| Error::new(format!("could not build the request: {e}")))
    }

    // SPEC-3.36.2
    impl Request {
        pub fn get(url: &str) -> RequestBuilder {
            RequestBuilder::new(reqwest::Method::GET, url)
        }
        pub fn post(url: &str) -> RequestBuilder {
            RequestBuilder::new(reqwest::Method::POST, url)
        }
        pub fn put(url: &str) -> RequestBuilder {
            RequestBuilder::new(reqwest::Method::PUT, url)
        }
        pub fn patch(url: &str) -> RequestBuilder {
            RequestBuilder::new(reqwest::Method::PATCH, url)
        }
        pub fn delete(url: &str) -> RequestBuilder {
            RequestBuilder::new(reqwest::Method::DELETE, url)
        }

        pub async fn send(self) -> Result<Response, Error> {
            // SPEC-3.36.7, SPEC-3.36.8: a non-2xx status is still Ok; the caller decides.
            let Self { builder, body } = self;
            let req = build_reqwest_request(client()?, builder, body)?;
            let resp = client()?.execute(req).await.map_err(Error::new)?;
            let status = resp.status().as_u16();
            // Header names are lowercased so `get` is case-insensitive
            // the way `gloo_net`'s is; a value that is not valid UTF-8 is
            // dropped rather than lossily converted, since every header
            // read here feeds a filename or a content type.
            let headers = resp
                .headers()
                .iter()
                .filter_map(|(k, v)| {
                    v.to_str()
                        .ok()
                        .map(|v| (k.as_str().to_ascii_lowercase(), v.to_string()))
                })
                .collect();
            let body = resp.bytes().await.map_err(Error::new)?.to_vec();
            Ok(Response {
                status,
                headers,
                body,
            })
        }
    }

    impl RequestBuilder {
        fn new(method: reqwest::Method, url: &str) -> Self {
            Self {
                method,
                url: url.to_string(),
                headers: Vec::new(),
            }
        }

        #[must_use]
        // SPEC-3.36.2
        pub fn header(mut self, key: &str, value: &str) -> Self {
            self.headers.push((key.to_string(), value.to_string()));
            self
        }

        /// Raw body, for the one caller that sends
        /// `application/x-www-form-urlencoded` (the OIDC token endpoint).
        /// Fallible to match `gloo_net`'s signature, which can fail
        /// converting the value into a JS body.
        // SPEC-3.36.3
        pub fn body(self, body: impl Into<Vec<u8>>) -> Result<Request, Error> {
            Ok(Request {
                builder: self,
                body: Body::Raw(body.into()),
            })
        }

        // SPEC-3.36.3
        pub fn json<T: Serialize + ?Sized>(self, value: &T) -> Result<Request, Error> {
            let bytes = serde_json::to_vec(value)
                .map_err(|e| Error::new(format!("could not encode the request body: {e}")))?;
            Ok(Request {
                builder: self,
                body: Body::Json(bytes),
            })
        }

        pub async fn send(self) -> Result<Response, Error> {
            Request {
                builder: self,
                body: Body::Empty,
            }
            .send()
            .await
        }
    }

    pub trait MultipartExt {
        fn multipart_file(
            self,
            file_name: &str,
            mime: &str,
            bytes: &[u8],
        ) -> Result<Request, Error>;
    }

    impl MultipartExt for RequestBuilder {
        fn multipart_file(
            self,
            file_name: &str,
            mime: &str,
            bytes: &[u8],
        ) -> Result<Request, Error> {
            // SPEC-3.36.4
            Ok(Request {
                builder: self,
                body: Body::Multipart {
                    file_name: file_name.to_string(),
                    mime: mime.to_string(),
                    bytes: bytes.to_vec(),
                },
            })
        }
    }

    /// The body is buffered at `send()` so the readers below take
    /// `&self`, matching `gloo_net::http::Response`. `hooks::fetch`
    /// relies on that: `handle_response` calls `json()` on the success
    /// branch and `text()` on the error branch of the same response.
    // SPEC-3.36.8, SPEC-3.36.10: buffered so readers take &self and may be called repeatedly.
    pub struct Response {
        status: u16,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    }

    /// The response headers, mirroring `gloo_net::http::Headers`'s
    /// `get`.
    pub struct Headers<'a> {
        pairs: &'a [(String, String)],
    }

    impl Headers<'_> {
        // SPEC-3.36.9
        pub fn get(&self, name: &str) -> Option<String> {
            let name = name.to_ascii_lowercase();
            self.pairs
                .iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| v.clone())
        }
    }

    impl Response {
        pub fn status(&self) -> u16 {
            self.status
        }

        // SPEC-3.36.9
        pub fn ok(&self) -> bool {
            (200..300).contains(&self.status)
        }

        pub fn headers(&self) -> Headers<'_> {
            Headers {
                pairs: &self.headers,
            }
        }

        // SPEC-3.36.10
        pub async fn text(&self) -> Result<String, Error> {
            Ok(String::from_utf8_lossy(&self.body).into_owned())
        }

        pub async fn json<T: serde::de::DeserializeOwned>(&self) -> Result<T, Error> {
            serde_json::from_slice(&self.body).map_err(Error::new)
        }

        pub async fn binary(&self) -> Result<Vec<u8>, Error> {
            Ok(self.body.clone())
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// CF-21: a `.json()` call with no explicit `.header("Content-Type", ...)`
        /// still ends up with the header set, the way the browser build's
        /// `gloo_net::Request::json()` already does implicitly.
        #[test]
        fn json_request_sets_content_type_without_explicit_header() {
            // Reqwest 0.13 + `rustls-no-provider` leaves the
            // crypto provider install to the caller. `main.rs` installs
            // `ring` on process start; a `#[test]` binary never runs
            // `main`, so `reqwest::Client::new()` here would panic with
            // "No rustls crypto provider is configured". Install the same
            // provider up-front; the duplicate-install path is tolerated.
            // TODO: remove when the provider moves to aws-lc-rs
            #[allow(deprecated)]
            let _ = rustls::crypto::ring::default_provider().install_default();
            let client = reqwest::Client::new();
            let builder = RequestBuilder::new(reqwest::Method::POST, "https://example.invalid/x");
            let body = Body::Json(serde_json::to_vec(&serde_json::json!({"a": 1})).unwrap());

            let req = build_reqwest_request(&client, builder, body).unwrap();

            assert_eq!(
                req.headers()
                    .get("content-type")
                    .map(|v| v.to_str().unwrap()),
                Some("application/json"),
            );
        }

        fn content_types(req: &reqwest::Request) -> Vec<String> {
            req.headers()
                .get_all("content-type")
                .iter()
                .map(|v| v.to_str().unwrap().to_string())
                .collect()
        }

        /// A caller-set `Content-Type` on a JSON body used to go
        /// out next to the one `Body::Json` adds, two values for one header.
        #[test]
        fn json_request_with_a_caller_content_type_sends_exactly_one() {
            // TODO: remove when the provider moves to aws-lc-rs
            #[allow(deprecated)]
            let _ = rustls::crypto::ring::default_provider().install_default();
            let client = reqwest::Client::new();
            let builder = RequestBuilder::new(reqwest::Method::POST, "https://example.invalid/x")
                .header("Content-Type", "application/json");
            let body = Body::Json(b"{}".to_vec());

            let req = build_reqwest_request(&client, builder, body).unwrap();

            assert_eq!(content_types(&req), vec!["application/json".to_string()]);
        }

        /// The same for a multipart upload, where a hand-set type
        /// would also lack the boundary the server needs to split the body.
        #[test]
        fn multipart_request_with_a_caller_content_type_keeps_only_the_boundary_one() {
            // TODO: remove when the provider moves to aws-lc-rs
            #[allow(deprecated)]
            let _ = rustls::crypto::ring::default_provider().install_default();
            let client = reqwest::Client::new();
            let builder = RequestBuilder::new(reqwest::Method::POST, "https://example.invalid/x")
                .header("content-type", "application/octet-stream");
            let body = Body::Multipart {
                file_name: "a.png".to_string(),
                mime: "image/png".to_string(),
                bytes: vec![1, 2, 3],
            };

            let req = build_reqwest_request(&client, builder, body).unwrap();

            let types = content_types(&req);
            assert_eq!(types.len(), 1, "{types:?}");
            assert!(
                types[0].starts_with("multipart/form-data; boundary="),
                "{types:?}"
            );
        }

        /// Other headers still pass through untouched.
        #[test]
        fn caller_headers_other_than_content_type_still_go_out() {
            // TODO: remove when the provider moves to aws-lc-rs
            #[allow(deprecated)]
            let _ = rustls::crypto::ring::default_provider().install_default();
            let client = reqwest::Client::new();
            let builder = RequestBuilder::new(reqwest::Method::POST, "https://example.invalid/x")
                .header("Authorization", "Bearer t");
            let req = build_reqwest_request(&client, builder, Body::Json(b"{}".to_vec())).unwrap();
            assert_eq!(req.headers().get("authorization").unwrap(), "Bearer t");
        }
    }
}

// SPEC-3.36.1
pub use imp::{Error, MultipartExt, Request, RequestBuilder, Response};
