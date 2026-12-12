//! xdg-desktop-portal ScreenCast client (org.freedesktop.portal.ScreenCast).
//!
//! Adapted from `scap` 0.1.0-beta.1 `capturer/engine/linux/portal.rs`
//! (MIT licensed, Copyright the scap authors) and simplified to a single
//! monitor session. The D-Bus interface definitions below were generated
//! with `dbus-codegen-rust` from the portal XML.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dbus::arg::{PropMap, RefArg, Variant};
use dbus::blocking::Connection;
use dbus::message::MatchRule;
use dbus::strings::{BusName, Interface};
use dbus::Path;

use crate::CaptureError;

trait OrgFreedesktopPortalScreenCast {
    fn create_session(&self, options: PropMap) -> Result<Path<'static>, dbus::Error>;
    fn select_sources(
        &self,
        session_handle: Path,
        options: PropMap,
    ) -> Result<Path<'static>, dbus::Error>;
    fn start(
        &self,
        session_handle: Path,
        parent_window: &str,
        options: PropMap,
    ) -> Result<Path<'static>, dbus::Error>;
    fn open_pipe_wire_remote(
        &self,
        session_handle: Path,
        options: PropMap,
    ) -> Result<dbus::arg::OwnedFd, dbus::Error>;
    fn available_source_types(&self) -> Result<u32, dbus::Error>;
    fn available_cursor_modes(&self) -> Result<u32, dbus::Error>;
}

impl<'a, T: dbus::blocking::BlockingSender, C: std::ops::Deref<Target = T>>
    OrgFreedesktopPortalScreenCast for dbus::blocking::Proxy<'a, C>
{
    fn create_session(&self, options: PropMap) -> Result<Path<'static>, dbus::Error> {
        self.method_call(
            "org.freedesktop.portal.ScreenCast",
            "CreateSession",
            (options,),
        )
        .map(|r: (Path<'static>,)| r.0)
    }

    fn select_sources(
        &self,
        session_handle: Path,
        options: PropMap,
    ) -> Result<Path<'static>, dbus::Error> {
        self.method_call(
            "org.freedesktop.portal.ScreenCast",
            "SelectSources",
            (session_handle, options),
        )
        .map(|r: (Path<'static>,)| r.0)
    }

    fn start(
        &self,
        session_handle: Path,
        parent_window: &str,
        options: PropMap,
    ) -> Result<Path<'static>, dbus::Error> {
        self.method_call(
            "org.freedesktop.portal.ScreenCast",
            "Start",
            (session_handle, parent_window, options),
        )
        .map(|r: (Path<'static>,)| r.0)
    }

    fn open_pipe_wire_remote(
        &self,
        session_handle: Path,
        options: PropMap,
    ) -> Result<dbus::arg::OwnedFd, dbus::Error> {
        self.method_call(
            "org.freedesktop.portal.ScreenCast",
            "OpenPipeWireRemote",
            (session_handle, options),
        )
        .map(|r: (dbus::arg::OwnedFd,)| r.0)
    }

    fn available_source_types(&self) -> Result<u32, dbus::Error> {
        use dbus::blocking::stdintf::org_freedesktop_dbus::Properties;
        Properties::get(
            self,
            "org.freedesktop.portal.ScreenCast",
            "AvailableSourceTypes",
        )
    }

    fn available_cursor_modes(&self) -> Result<u32, dbus::Error> {
        use dbus::blocking::stdintf::org_freedesktop_dbus::Properties;
        Properties::get(
            self,
            "org.freedesktop.portal.ScreenCast",
            "AvailableCursorModes",
        )
    }
}

#[derive(Debug)]
struct RequestResponse {
    response: u32,
    results: PropMap,
}

impl dbus::arg::ReadAll for RequestResponse {
    fn read(i: &mut dbus::arg::Iter) -> Result<Self, dbus::arg::TypeMismatchError> {
        Ok(Self {
            response: i.read()?,
            results: i.read()?,
        })
    }
}

impl dbus::arg::AppendAll for RequestResponse {
    fn append(&self, i: &mut dbus::arg::IterAppend) {
        dbus::arg::RefArg::append(&self.response, i);
        dbus::arg::RefArg::append(&self.results, i);
    }
}

impl dbus::message::SignalArgs for RequestResponse {
    const NAME: &'static str = "Response";
    const INTERFACE: &'static str = "org.freedesktop.portal.Request";
}

fn portal_error(context: &str, err: dbus::Error) -> CaptureError {
    CaptureError::Backend(format!("ScreenCast portal {context}: {err}"))
}

fn response_error(response: u32, context: &str) -> CaptureError {
    match response {
        1 => CaptureError::PermissionDenied,
        code => CaptureError::Backend(format!(
            "ScreenCast {context} ended with portal response {code}"
        )),
    }
}

/// One open portal ScreenCast session for the primary monitor.
pub struct ScreenCastSession {
    connection: Connection,
    session_handle: Path<'static>,
    node_id: u32,
    remote_fd: Option<std::os::fd::OwnedFd>,
}

impl ScreenCastSession {
    pub fn open(timeout: Duration) -> Result<Self, CaptureError> {
        let connection = Connection::new_session()
            .map_err(|e| CaptureError::Backend(format!("D-Bus session bus: {e}")))?;
        // The portal derives the request object path from `handle_token`, so
        // every request must carry its own token (reusing one crossed the
        // Response signals between CreateSession and SelectSources).
        let base = format!(
            "ssc_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        let mut request_seq = 0u32;
        let mut next_token = || {
            request_seq += 1;
            format!("{base}_{request_seq}")
        };

        let proxy = connection.with_proxy(
            "org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            Duration::from_secs(10),
        );

        let mut create_args = PropMap::new();
        create_args.insert("handle_token".into(), Variant(Box::new(next_token())));
        create_args.insert(
            "session_handle_token".into(),
            Variant(Box::new(next_token())),
        );
        let request = proxy
            .create_session(create_args)
            .map_err(|e| portal_error("CreateSession", e))?;
        let result = wait_for_response(&connection, request, timeout)
            .map_err(|e| portal_error("CreateSession", e))?
            .ok_or_else(|| CaptureError::Backend("ScreenCast CreateSession: no response".into()))?;
        if result.response != 0 {
            return Err(response_error(result.response, "CreateSession"));
        }
        let session_handle = result
            .results
            .get("session_handle")
            .and_then(|h| h.0.as_str().map(|s| Path::from(s.to_string())))
            .ok_or_else(|| {
                CaptureError::Backend("ScreenCast CreateSession returned no session handle".into())
            })?;

        // Restrict the dialog to displays (monitors and the compositor's
        // virtual screen); SSC shares screens, not individual windows.
        let source_types = proxy.available_source_types().unwrap_or(3) & 5;
        let source_types = if source_types == 0 { 3 } else { source_types };
        let cursor_mode: u32 = match proxy.available_cursor_modes() {
            Ok(modes) if modes & 2 == 2 => 2,
            _ => 1,
        };
        let mut select_args = PropMap::new();
        select_args.insert("handle_token".into(), Variant(Box::new(next_token())));
        select_args.insert("types".into(), Variant(Box::new(source_types)));
        select_args.insert("multiple".into(), Variant(Box::new(false)));
        select_args.insert("cursor_mode".into(), Variant(Box::new(cursor_mode)));
        let request = proxy
            .select_sources(session_handle.clone(), select_args)
            .map_err(|e| portal_error("SelectSources", e))?;
        let result = wait_for_response(&connection, request, timeout)
            .map_err(|e| portal_error("SelectSources", e))?
            .ok_or_else(|| CaptureError::Backend("ScreenCast SelectSources: no response".into()))?;
        if result.response != 0 {
            return Err(response_error(result.response, "SelectSources"));
        }

        let request = proxy
            .start(session_handle.clone(), "", PropMap::new())
            .map_err(|e| portal_error("Start", e))?;
        let result = wait_for_response(&connection, request, timeout)
            .map_err(|e| portal_error("Start", e))?
            .ok_or_else(|| CaptureError::Backend("ScreenCast Start: no response".into()))?;
        if result.response != 0 {
            return Err(response_error(result.response, "Start"));
        }
        let node_id = result
            .results
            .get("streams")
            .and_then(stream_node_id)
            .ok_or_else(|| {
                let keys: Vec<&str> = result.results.keys().map(String::as_str).collect();
                let streams = result
                    .results
                    .get("streams")
                    .map(|v| format!("{v:?}"))
                    .unwrap_or_else(|| "absent".into());
                CaptureError::Backend(format!(
                    "ScreenCast Start returned no PipeWire stream (response {}, keys {keys:?}, streams {streams})",
                    result.response
                ))
            })?;

        let remote_fd = proxy
            .open_pipe_wire_remote(session_handle.clone(), PropMap::new())
            .map_err(|e| portal_error("OpenPipeWireRemote", e))?;

        Ok(Self {
            connection,
            session_handle,
            node_id,
            remote_fd: Some(remote_fd),
        })
    }

    pub fn node_id(&self) -> u32 {
        self.node_id
    }

    pub fn take_remote_fd(&mut self) -> Option<std::os::fd::OwnedFd> {
        self.remote_fd.take()
    }
}

impl Drop for ScreenCastSession {
    fn drop(&mut self) {
        let proxy = self.connection.with_proxy(
            "org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            Duration::from_secs(2),
        );
        let _: Result<(), dbus::Error> = proxy.method_call(
            "org.freedesktop.portal.Session",
            "Close",
            (self.session_handle.clone(),),
        );
    }
}

/// Waits for the `org.freedesktop.portal.Request.Response` signal that
/// answers a portal request. Runs until the timeout so the user has time to
/// answer the permission dialog.
fn wait_for_response(
    connection: &Connection,
    request: Path<'static>,
    timeout: Duration,
) -> Result<Option<RequestResponse>, dbus::Error> {
    let response: Arc<Mutex<Option<RequestResponse>>> = Arc::new(Mutex::new(None));
    let got_response = Arc::new(AtomicBool::new(false));

    let mut rule = MatchRule::new();
    rule.path = Some(request.clone());
    rule.msg_type = Some(dbus::MessageType::Signal);
    rule.sender = Some(BusName::from("org.freedesktop.portal.Desktop"));
    rule.interface = Some(Interface::from("org.freedesktop.portal.Request"));

    let response_ref = Arc::clone(&response);
    let got_ref = Arc::clone(&got_response);
    let _match = connection.add_match(rule, move |res: RequestResponse, _: &Connection, _| {
        if let Ok(mut slot) = response_ref.lock() {
            *slot = Some(res);
        }
        got_ref.store(true, Ordering::SeqCst);
        false
    })?;

    let deadline = std::time::Instant::now() + timeout;
    while std::time::Instant::now() < deadline {
        connection.process(Duration::from_millis(100))?;
        if got_response.load(Ordering::SeqCst) {
            break;
        }
    }

    let result = response.lock().ok().and_then(|mut slot| slot.take());
    Ok(result)
}

/// Extracts the PipeWire node id from the portal `streams` result:
/// `a(ua{sv})` — first stream, first tuple element. The element arrives either
/// as a bare integer or wrapped in a one-element `Variant`, depending on the
/// portal implementation.
fn stream_node_id(streams: &Variant<Box<dyn RefArg>>) -> Option<u32> {
    let mut streams_iter = streams.as_iter()?;
    let stream = streams_iter.next()?;
    let mut stream_iter = stream.as_iter()?;
    let field = stream_iter.next()?;
    let id = match field.as_u64() {
        Some(id) => id,
        None => field.as_iter()?.next()?.as_u64()?,
    };
    u32::try_from(id).ok()
}
