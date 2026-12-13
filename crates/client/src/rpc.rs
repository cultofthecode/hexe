//! Connections to endpoints; today only the local runner.
//!
//! All runner I/O runs on one tokio runtime on a thread of its own, the [`Runtime`]. GPUI code
//! never polls tokio I/O. It awaits runtime-agnostic channels in `cx.spawn`, updates an entity
//! and calls `cx.notify()`.

use std::collections::HashMap;
use std::future::Future;
use std::path::Path;
use std::time::Duration;
use std::{fmt, io, thread};

use gpui::{App, AppContext, Context, Entity, Global, SharedString};
use hexe_shared::jsonrpc::{
    ErrorObject, METHOD_NOT_FOUND, Notification, Request, RequestId, Response,
};
use hexe_shared::protocol::{
    INITIALIZE, InitializeParams, InitializeResult, PROTOCOL_VERSION, UNSUPPORTED_PROTOCOL_VERSION,
};
use hexe_shared::{APP_NAME, RUNNER_NAME};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::runtime::{Builder, Handle};
use tokio::sync::{mpsc, oneshot};

use crate::local_runner;

/// How long the client waits for the runner to answer `initialize`.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// How long the app waits at quit for the local runner to take its `keepRunning` value.
const QUIT_TELL_TIMEOUT: Duration = Duration::from_secs(2);

/// The tokio runtime that does the runner I/O of the whole app, on a thread of its own. It is a
/// GPUI global, installed by [`init`], and it stops when it is dropped.
#[derive(Debug)]
pub struct Runtime {
    handle: Handle,
    _shutdown: oneshot::Sender<()>,
}

impl Global for Runtime {}

/// Starts the [`Runtime`] and installs it as a GPUI global.
pub fn init(cx: &mut App) {
    let runtime = Runtime::start().expect("cannot start the runtime for runner I/O");
    cx.set_global(runtime);
}

impl Runtime {
    /// Starts a single-threaded tokio runtime on a new thread. The thread ends when the
    /// returned value is dropped.
    fn start() -> io::Result<Self> {
        let runtime = Builder::new_current_thread().enable_all().build()?;
        let handle = runtime.handle().clone();
        let (shutdown, stopped) = oneshot::channel::<()>();
        thread::Builder::new()
            .name("hexe-rpc".into())
            .spawn(move || runtime.block_on(stopped).ok())?;
        Ok(Self {
            handle,
            _shutdown: shutdown,
        })
    }

    /// Runs `f` inside the runtime's context, for tokio calls that must be made there.
    pub fn enter<R>(&self, f: impl FnOnce() -> R) -> R {
        let _context = self.handle.enter();
        f()
    }

    /// Runs `future` on the runtime. The returned channel delivers its output and can be awaited
    /// on any executor, such as GPUI's.
    pub fn spawn<F>(&self, future: F) -> oneshot::Receiver<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        let (sender, receiver) = oneshot::channel();
        self.handle
            .spawn(async move { sender.send(future.await).ok() });
        receiver
    }
}

/// Where the connection to an endpoint stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EndpointStatus {
    /// The client is starting or reaching the endpoint.
    Connecting,
    /// The endpoint accepted the `initialize` handshake.
    Connected,
    /// The endpoint cannot be reached, or it closed the connection. Holds the reason.
    Failed(SharedString),
}

/// One endpoint the client talks to, held in an [`Entity`] so views can observe its status.
#[derive(Debug)]
pub struct Endpoint {
    name: SharedString,
    status: EndpointStatus,
    connection: Option<Connection>,
    keep_running: bool,
}

impl Endpoint {
    /// The local runner. Starts it when none is running and connects to it in the background.
    /// `keep_running` says whether the runner keeps running when no client is connected, for
    /// example after the app closes. The runner learns it once connected.
    pub fn local_runner(keep_running: bool, cx: &mut App) -> Entity<Self> {
        let endpoint = cx.new(|_| Self::connecting(RUNNER_NAME, keep_running));
        let connecting = cx
            .global::<Runtime>()
            .spawn(connect_local_runner(keep_running));
        let target = endpoint.clone();
        cx.spawn(async move |cx| {
            let outcome = connecting.await.unwrap_or_else(|_| Err(runtime_stopped()));
            cx.update(|cx| apply_local_runner(outcome, target, cx)).ok();
        })
        .detach();
        endpoint
    }

    /// The name of the endpoint, as shown to the user.
    pub fn name(&self) -> &SharedString {
        &self.name
    }

    /// Where the connection stands.
    pub fn status(&self) -> &EndpointStatus {
        &self.status
    }

    /// The open connection, for the slices that call the endpoint.
    pub fn connection(&self) -> Option<&Connection> {
        self.connection.as_ref()
    }

    /// Changes whether the runner keeps running when no client is connected, and tells the
    /// runner if it is connected. The runner applies it when its last client disconnects.
    pub fn set_keep_running(&mut self, keep_running: bool, cx: &mut Context<Self>) {
        self.keep_running = keep_running;
        self.send_keep_running(cx);
    }

    /// Tells the connected runner whether to keep running, in the background.
    fn send_keep_running(&self, cx: &mut App) {
        if let Some(call) = self.keep_running_call() {
            cx.spawn(async move |_| call.await).detach();
        }
    }

    /// The call that tells the connected runner whether to keep running, or `None` when no
    /// runner is connected. A failure is only logged: the runner then keeps its previous setting.
    fn keep_running_call(&self) -> Option<impl Future<Output = ()> + use<>> {
        let connection = self.connection.clone()?;
        let keep_running = self.keep_running;
        Some(async move {
            if let Err(error) = local_runner::set_keep_running(&connection, keep_running).await {
                eprintln!("cannot tell {RUNNER_NAME} whether to keep running: {error}");
            }
        })
    }

    /// A new endpoint that is not connected yet.
    fn connecting(name: impl Into<SharedString>, keep_running: bool) -> Self {
        Self {
            name: name.into(),
            status: EndpointStatus::Connecting,
            connection: None,
            keep_running,
        }
    }

    /// Records the connection the endpoint accepted.
    fn connected(&mut self, connection: Connection) {
        self.status = EndpointStatus::Connected;
        self.connection = Some(connection);
    }

    /// Records why the endpoint cannot be used and drops its connection.
    fn failed(&mut self, reason: impl Into<SharedString>) {
        self.status = EndpointStatus::Failed(reason.into());
        self.connection = None;
    }
}

/// Tells the local runner, over a connection of its own, whether to keep running, and blocks
/// until it answers or [`QUIT_TELL_TIMEOUT`] has passed. The app calls it when it quits: GPUI
/// waits only briefly for quit tasks, and the endpoint may not be connected yet. Does nothing
/// when no runner listens. A failure is only logged: the runner then keeps its previous value.
pub fn tell_local_runner_on_quit(keep_running: bool, cx: &App) {
    let telling = cx.global::<Runtime>().spawn(async move {
        let socket = local_runner::socket_path()?;
        tokio::time::timeout(
            QUIT_TELL_TIMEOUT,
            local_runner::tell_keep_running(&socket, keep_running),
        )
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "no answer in time"))?
    });
    match telling.blocking_recv() {
        Ok(Ok(())) => {}
        Ok(Err(error)) if is_worth_retrying(&error) => {}
        Ok(Err(error)) => eprintln!("cannot tell {RUNNER_NAME} whether to keep running: {error}"),
        Err(_) => eprintln!("{}", runtime_stopped()),
    }
}

/// Starts the local runner if needed, connects to it and performs the handshake. Runs on the
/// [`Runtime`].
async fn connect_local_runner(keep_running: bool) -> io::Result<Connection> {
    let socket = local_runner::socket_path()?;
    connect_with_retry(&socket, keep_running).await
}

/// Connects to the runner at `socket`, and tries once more after a failure that a new runner can
/// fix. A runner that stops because it was unused can accept the probe of
/// [`local_runner::ensure_running`] and then close before the handshake. A runner this client
/// cannot talk to is stopped. In both cases the second try finds no runner and starts a new one.
async fn connect_with_retry(socket: &Path, keep_running: bool) -> io::Result<Connection> {
    match connect_once(socket, keep_running).await {
        Err(error) if is_worth_retrying(&error) => connect_once(socket, keep_running).await,
        outcome => outcome,
    }
}

/// Starts the runner at `socket` if needed, connects to it, performs the handshake and tells it
/// whether to keep running. A runner from another version of Hexe is left alone, because another
/// app may use it; the error tells the user how to stop it.
async fn connect_once(socket: &Path, keep_running: bool) -> io::Result<Connection> {
    local_runner::ensure_running(socket, keep_running).await?;
    let stream = local_runner::connect(socket).await?;
    let runner = local_runner::peer_pid(&stream);
    let connection = Connection::open(stream);
    match introduce(&connection, keep_running).await? {
        Ok(()) => Ok(connection),
        Err(CallError::Rpc(error)) if is_outdated(&error) => Err(outdated(runner, &error)),
        Err(CallError::Closed) => Err(io::Error::new(
            io::ErrorKind::ConnectionAborted,
            format!("{RUNNER_NAME} closed the connection during the handshake"),
        )),
        Err(error) => Err(io::Error::new(io::ErrorKind::InvalidData, error)),
    }
}

/// Performs the `initialize` handshake and tells the runner whether to keep running, giving up
/// after [`HANDSHAKE_TIMEOUT`].
async fn introduce(
    connection: &Connection,
    keep_running: bool,
) -> io::Result<Result<(), CallError>> {
    let calls = async {
        connection.initialize().await?;
        local_runner::set_keep_running(connection, keep_running).await
    };
    tokio::time::timeout(HANDSHAKE_TIMEOUT, calls)
        .await
        .map_err(|_| {
            io::Error::new(
                io::ErrorKind::TimedOut,
                format!("{RUNNER_NAME} did not answer the handshake in time"),
            )
        })
}

/// Whether the runner is from another version of Hexe: it speaks another protocol version, or it
/// does not know a method this client needs, such as `lifetime/setKeepRunning`.
fn is_outdated(error: &ErrorObject) -> bool {
    matches!(error.code, UNSUPPORTED_PROTOCOL_VERSION | METHOD_NOT_FOUND)
}

/// The error for a runner from another version of Hexe. It is not stopped: another app may use
/// it and its sessions. A retry cannot fix this, so the error has the kind `Unsupported`.
fn outdated(runner: Option<i32>, error: &ErrorObject) -> io::Error {
    let process = runner.map_or_else(String::new, |pid| format!(" (process {pid})"));
    let stop = runner.map_or_else(
        || format!("stop {RUNNER_NAME}"),
        |pid| format!("stop it with `kill {pid}`"),
    );
    io::Error::new(
        io::ErrorKind::Unsupported,
        format!(
            "{RUNNER_NAME}{process} is from another version of Hexe ({error}). Quit the Hexe app \
             that uses it, or {stop}, then start Hexe again."
        ),
    )
}

/// Whether a second try can succeed: only after the runner went away or closed the connection.
/// Other failures, such as an unsafe socket directory, a timeout or a runner from another version,
/// would only fail again.
fn is_worth_retrying(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::NotFound
            | io::ErrorKind::ConnectionRefused
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::BrokenPipe
    )
}

/// Shows the outcome of connecting to the local runner on `endpoint`, and tells a connected
/// runner whether to keep running.
fn apply_local_runner(outcome: io::Result<Connection>, endpoint: Entity<Endpoint>, cx: &mut App) {
    let connection = match outcome {
        Ok(connection) => connection,
        Err(error) => {
            return update_endpoint(&endpoint, cx, |endpoint| endpoint.failed(error.to_string()));
        }
    };
    watch_for_close(endpoint.clone(), connection.clone(), cx);
    endpoint.update(cx, |endpoint, cx| {
        endpoint.connected(connection);
        endpoint.send_keep_running(cx);
        cx.notify();
    });
}

/// Marks `endpoint` as failed when the endpoint closes `connection`.
fn watch_for_close(endpoint: Entity<Endpoint>, connection: Connection, cx: &mut App) {
    cx.spawn(async move |cx| {
        connection.closed().await;
        endpoint
            .update(cx, |endpoint, cx| {
                endpoint.failed(format!("{} closed the connection", endpoint.name));
                cx.notify();
            })
            .ok();
    })
    .detach();
}

/// Changes `endpoint` and tells its observers.
fn update_endpoint(endpoint: &Entity<Endpoint>, cx: &mut App, change: impl FnOnce(&mut Endpoint)) {
    endpoint.update(cx, |endpoint, cx| {
        change(endpoint);
        cx.notify();
    });
}

/// The error for a task whose runtime stopped before it finished.
fn runtime_stopped() -> io::Error {
    io::Error::other("the runtime for runner I/O stopped")
}

/// A connection to one endpoint. Clones share the connection. Its I/O runs on the [`Runtime`].
/// Its methods only use runtime-agnostic channels, so they can be awaited on any executor.
#[derive(Debug, Clone)]
pub struct Connection {
    commands: mpsc::UnboundedSender<Command>,
}

/// What a [`Connection`] asks its I/O task to do.
#[derive(Debug)]
enum Command {
    /// Send a request and hand its response back.
    Call(Call),
    /// Hand the params of every notification with this method to the subscriber.
    Subscribe(Subscriber),
}

/// One subscriber to the notifications with one method.
#[derive(Debug)]
struct Subscriber {
    method: String,
    params: mpsc::UnboundedSender<Value>,
}

/// A request on its way to the endpoint, with the channel for its response.
#[derive(Debug)]
struct Call {
    method: String,
    params: Value,
    reply: oneshot::Sender<Response>,
}

/// Why a call to an endpoint failed.
#[derive(Debug)]
pub enum CallError {
    /// The connection closed before the response arrived.
    Closed,
    /// The params cannot be written as JSON.
    Encode(serde_json::Error),
    /// The result does not have the expected shape.
    Decode(serde_json::Error),
    /// The endpoint answered with an error.
    Rpc(ErrorObject),
}

impl fmt::Display for CallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Closed => write!(f, "the connection closed before the response arrived"),
            Self::Encode(error) => write!(f, "cannot encode the params: {error}"),
            Self::Decode(error) => write!(f, "unexpected result: {error}"),
            Self::Rpc(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for CallError {}

impl Connection {
    /// Starts the I/O of a connection over `stream`. Must be called on the [`Runtime`].
    pub fn open(stream: UnixStream) -> Self {
        let (reader, writer) = stream.into_split();
        Self::over(reader, writer)
    }

    /// Starts the I/O of a connection that reads responses from `reader` and writes requests to
    /// `writer`. Must be called on the [`Runtime`].
    fn over(
        reader: impl AsyncRead + Unpin + Send + 'static,
        writer: impl AsyncWrite + Unpin + Send + 'static,
    ) -> Self {
        let (commands, receiver) = mpsc::unbounded_channel();
        tokio::spawn(run(reader, writer, receiver));
        Self { commands }
    }

    /// Sends the request `method` with `params` and waits for its result.
    ///
    /// # Errors
    ///
    /// Fails when the connection is closed, when the endpoint answers with an error, or when the
    /// params or the result do not match their types.
    pub async fn call<R: DeserializeOwned>(
        &self,
        method: &str,
        params: impl Serialize,
    ) -> Result<R, CallError> {
        let params = serde_json::to_value(params).map_err(CallError::Encode)?;
        let (reply, response) = oneshot::channel();
        let call = Call {
            method: method.to_owned(),
            params,
            reply,
        };
        self.commands
            .send(Command::Call(call))
            .map_err(|_| CallError::Closed)?;
        let response = response.await.map_err(|_| CallError::Closed)?;
        let result = response.into_result().map_err(CallError::Rpc)?;
        serde_json::from_value(result).map_err(CallError::Decode)
    }

    /// Performs the protocol handshake.
    ///
    /// # Errors
    ///
    /// Fails like [`Connection::call`], for example when the endpoint speaks another protocol
    /// version.
    pub async fn initialize(&self) -> Result<InitializeResult, CallError> {
        let params = InitializeParams {
            protocol_version: PROTOCOL_VERSION,
            client_name: format!("{APP_NAME} client"),
        };
        self.call(INITIALIZE, params).await
    }

    /// The params of every notification `method` that the endpoint sends from now on, in order.
    /// Subscribe before the call that causes the notifications, so none is missed. The channel
    /// ends when the connection closes. Dropping it ends the subscription.
    pub fn subscribe(&self, method: &str) -> mpsc::UnboundedReceiver<Value> {
        let (params, receiver) = mpsc::unbounded_channel();
        let subscriber = Subscriber {
            method: method.to_owned(),
            params,
        };
        self.commands.send(Command::Subscribe(subscriber)).ok();
        receiver
    }

    /// Resolves when the connection has closed.
    pub async fn closed(&self) {
        self.commands.closed().await
    }
}

/// Sends each call as one line, hands each response line to its caller and each notification to
/// its subscribers, until the endpoint closes the connection, sends a line that is neither a
/// notification nor a response to a numeric request id, a write fails, or every [`Connection`]
/// is dropped. Writing runs in its own task, so a full socket buffer never stops the reading of
/// responses.
async fn run(
    reader: impl AsyncRead + Unpin,
    writer: impl AsyncWrite + Unpin + Send + 'static,
    mut commands: mpsc::UnboundedReceiver<Command>,
) {
    let (outgoing, to_write) = mpsc::unbounded_channel();
    let mut writing = tokio::spawn(write_lines(writer, to_write));
    let mut lines = BufReader::new(reader).lines();
    let mut pending = Pending::default();
    let mut subscribers = Subscribers::default();
    loop {
        tokio::select! {
            command = commands.recv() => {
                let Some(command) = command else { break };
                if !perform(command, &mut pending, &mut subscribers, &outgoing) {
                    break;
                }
            }
            line = lines.next_line() => {
                let Ok(Some(line)) = line else { break };
                if !route(&line, &mut pending, &mut subscribers) {
                    break;
                }
            }
            _ = &mut writing => break,
        }
    }
}

/// Sends a call to the writer or adds a subscriber. Returns false when the writer has stopped.
fn perform(
    command: Command,
    pending: &mut Pending,
    subscribers: &mut Subscribers,
    outgoing: &mpsc::UnboundedSender<String>,
) -> bool {
    match command {
        Command::Call(call) => outgoing.send(pending.register(call)).is_ok(),
        Command::Subscribe(subscriber) => {
            subscribers.add(subscriber);
            true
        }
    }
}

/// Hands a notification line to its subscribers and any other line to the call it answers.
/// Returns false for a line that is neither a notification nor a response, as
/// [`Pending::resolve`] does.
fn route(line: &str, pending: &mut Pending, subscribers: &mut Subscribers) -> bool {
    match serde_json::from_str::<Notification>(line) {
        Ok(notification) => {
            subscribers.deliver(notification);
            true
        }
        Err(_) => pending.resolve(line),
    }
}

/// Writes each line to the endpoint until the connection fails or no more lines come.
async fn write_lines(
    mut writer: impl AsyncWrite + Unpin,
    mut lines: mpsc::UnboundedReceiver<String>,
) {
    while let Some(line) = lines.recv().await {
        if writer.write_all(line.as_bytes()).await.is_err() {
            break;
        }
    }
}

/// The subscribers to notifications, by method.
#[derive(Debug, Default)]
struct Subscribers {
    by_method: HashMap<String, Vec<mpsc::UnboundedSender<Value>>>,
}

impl Subscribers {
    /// Adds `subscriber` to the subscribers of its method.
    fn add(&mut self, subscriber: Subscriber) {
        self.by_method
            .entry(subscriber.method)
            .or_default()
            .push(subscriber.params);
    }

    /// Hands the params of `notification` to each subscriber of its method, and forgets the
    /// subscribers that dropped their channel. A notification nobody subscribed to is dropped.
    fn deliver(&mut self, notification: Notification) {
        let Some(subscribers) = self.by_method.get_mut(&notification.method) else {
            return;
        };
        subscribers.retain(|params| params.send(notification.params.clone()).is_ok());
    }
}

/// The calls that wait for their response, by request id.
#[derive(Debug, Default)]
struct Pending {
    last_id: i64,
    replies: HashMap<i64, oneshot::Sender<Response>>,
}

impl Pending {
    /// Gives `call` the next request id, keeps its reply channel and returns the request line.
    fn register(&mut self, call: Call) -> String {
        self.last_id += 1;
        self.replies.insert(self.last_id, call.reply);
        let request = Request::new(RequestId::Number(self.last_id), call.method, call.params);
        serde_json::to_string(&request).expect("JSON-RPC requests always serialize") + "\n"
    }

    /// Hands a response line to the call it answers, and drops a response to an id that no call
    /// waits for. Returns false for a line that is not a response to a numeric request id: the
    /// client cannot tell which call it answers, so the connection is closed and every waiting
    /// call fails.
    fn resolve(&mut self, line: &str) -> bool {
        let Ok(response) = serde_json::from_str::<Response>(line) else {
            return false;
        };
        let Some(RequestId::Number(id)) = response.id else {
            return false;
        };
        if let Some(reply) = self.replies.remove(&id) {
            reply.send(response).ok();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use hexe_shared::jsonrpc::METHOD_NOT_FOUND;
    use serde_json::json;
    use tokio::io::Lines;
    use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};

    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// The endpoint side of a connection: reads requests and writes responses.
    struct FakeEndpoint {
        lines: Lines<BufReader<OwnedReadHalf>>,
        writer: OwnedWriteHalf,
    }

    impl FakeEndpoint {
        async fn next_request(&mut self) -> Request {
            let line = self.lines.next_line().await.unwrap().unwrap();
            serde_json::from_str(&line).unwrap()
        }

        async fn respond(&mut self, request: &Request, result: Result<Value, ErrorObject>) {
            let response = Response::new(Some(request.id.clone()), result);
            let line = serde_json::to_string(&response).unwrap() + "\n";
            self.writer.write_all(line.as_bytes()).await.unwrap();
        }
    }

    fn connect() -> (Connection, FakeEndpoint) {
        let (client, endpoint) = UnixStream::pair().unwrap();
        let (reader, writer) = endpoint.into_split();
        let endpoint = FakeEndpoint {
            lines: BufReader::new(reader).lines(),
            writer,
        };
        (Connection::open(client), endpoint)
    }

    #[tokio::test]
    async fn call_returns_the_result_of_its_response() {
        let (connection, mut endpoint) = connect();

        let call =
            tokio::spawn(async move { connection.call::<String>("echo", json!("hi")).await });
        let request = endpoint.next_request().await;
        endpoint.respond(&request, Ok(request.params.clone())).await;

        assert_eq!(request.method, "echo");
        assert_eq!(call.await.unwrap().unwrap(), "hi");
    }

    #[tokio::test]
    async fn responses_out_of_order_reach_their_callers() {
        let (connection, mut endpoint) = connect();
        let other = connection.clone();

        let first = tokio::spawn(async move { connection.call::<String>("echo", "first").await });
        let first_request = endpoint.next_request().await;
        let second = tokio::spawn(async move { other.call::<String>("echo", "second").await });
        let second_request = endpoint.next_request().await;
        endpoint
            .respond(&second_request, Ok(second_request.params.clone()))
            .await;
        endpoint
            .respond(&first_request, Ok(first_request.params.clone()))
            .await;

        assert_eq!(first.await.unwrap().unwrap(), "first");
        assert_eq!(second.await.unwrap().unwrap(), "second");
    }

    #[tokio::test]
    async fn call_returns_the_error_the_endpoint_answers() {
        let (connection, mut endpoint) = connect();

        let call = tokio::spawn(async move { connection.call::<Value>("nope", ()).await });
        let request = endpoint.next_request().await;
        endpoint
            .respond(&request, Err(ErrorObject::new(METHOD_NOT_FOUND, "unknown")))
            .await;

        let error = call.await.unwrap().unwrap_err();
        assert!(matches!(error, CallError::Rpc(error) if error.code == METHOD_NOT_FOUND));
    }

    #[tokio::test]
    async fn call_fails_when_the_endpoint_closes_the_connection() {
        let (connection, mut endpoint) = connect();

        let call = tokio::spawn(async move { connection.call::<Value>("echo", ()).await });
        endpoint.next_request().await;
        drop(endpoint);

        assert!(matches!(call.await.unwrap(), Err(CallError::Closed)));
    }

    #[tokio::test]
    async fn closed_resolves_when_the_endpoint_closes_the_connection() {
        let (connection, endpoint) = connect();

        drop(endpoint);

        connection.closed().await;
    }

    #[tokio::test]
    async fn initialize_sends_the_protocol_version() {
        let (connection, mut endpoint) = connect();

        let call = tokio::spawn(async move { connection.initialize().await });
        let request = endpoint.next_request().await;
        let result = InitializeResult {
            protocol_version: PROTOCOL_VERSION,
            server_name: RUNNER_NAME.to_owned(),
        };
        endpoint
            .respond(&request, Ok(serde_json::to_value(&result).unwrap()))
            .await;

        let params: InitializeParams = serde_json::from_value(request.params).unwrap();
        assert_eq!(request.method, INITIALIZE);
        assert_eq!(params.protocol_version, PROTOCOL_VERSION);
        assert_eq!(call.await.unwrap().unwrap(), result);
    }

    #[tokio::test]
    async fn large_requests_and_responses_do_not_block_each_other() {
        let (connection, endpoint) = connect();
        let payload = "x".repeat(4 * 1024 * 1024);

        let answers = tokio::time::timeout(
            Duration::from_secs(10),
            echo_two_large_calls(connection, endpoint, payload.clone()),
        )
        .await
        .expect("the connection deadlocked");

        assert_eq!(answers, (payload.clone(), payload));
    }

    /// Sends two large calls. The endpoint answers the first one before it reads the second, so
    /// the client must read while it writes.
    async fn echo_two_large_calls(
        connection: Connection,
        mut endpoint: FakeEndpoint,
        payload: String,
    ) -> (String, String) {
        let other = connection.clone();
        let second_payload = payload.clone();
        let first = tokio::spawn(async move { connection.call::<String>("echo", payload).await });
        let first_request = endpoint.next_request().await;
        let second =
            tokio::spawn(async move { other.call::<String>("echo", second_payload).await });
        endpoint
            .respond(&first_request, Ok(first_request.params.clone()))
            .await;
        let second_request = endpoint.next_request().await;
        endpoint
            .respond(&second_request, Ok(second_request.params.clone()))
            .await;
        (
            first.await.unwrap().unwrap(),
            second.await.unwrap().unwrap(),
        )
    }

    impl FakeEndpoint {
        async fn notify(&mut self, method: &str, params: Value) {
            let notification = Notification::new(method, params);
            let line = serde_json::to_string(&notification).unwrap() + "\n";
            self.writer.write_all(line.as_bytes()).await.unwrap();
        }
    }

    #[tokio::test]
    async fn notifications_reach_their_subscribers_in_order() {
        let (connection, mut endpoint) = connect();
        let mut events = connection.subscribe("sessions/event");
        let mut others = connection.subscribe("other/event");
        let caller = connection.clone();
        let call = tokio::spawn(async move { caller.call::<Value>("echo", ()).await });
        let request = endpoint.next_request().await;
        endpoint.respond(&request, Ok(Value::Null)).await;
        call.await.unwrap().unwrap();

        endpoint.notify("sessions/event", json!(1)).await;
        endpoint.notify("unknown/event", json!(0)).await;
        endpoint.notify("sessions/event", json!(2)).await;
        drop(endpoint);

        assert_eq!(events.recv().await, Some(json!(1)));
        assert_eq!(events.recv().await, Some(json!(2)));
        assert_eq!(events.recv().await, None);
        assert_eq!(others.recv().await, None);
    }

    #[tokio::test]
    async fn a_notification_before_its_response_is_not_lost() {
        let (connection, mut endpoint) = connect();
        let mut events = connection.subscribe("sessions/event");

        let call = tokio::spawn(async move { connection.call::<String>("start", ()).await });
        let request = endpoint.next_request().await;
        endpoint.notify("sessions/event", json!("early")).await;
        endpoint.respond(&request, Ok(json!("started"))).await;

        assert_eq!(call.await.unwrap().unwrap(), "started");
        assert_eq!(events.recv().await, Some(json!("early")));
    }

    #[tokio::test]
    async fn a_notification_nobody_subscribed_to_keeps_the_connection_open() {
        let (connection, mut endpoint) = connect();

        let call = tokio::spawn(async move { connection.call::<String>("echo", "hi").await });
        let request = endpoint.next_request().await;
        endpoint.notify("sessions/event", json!(1)).await;
        endpoint.respond(&request, Ok(request.params.clone())).await;

        assert_eq!(call.await.unwrap().unwrap(), "hi");
    }

    #[tokio::test]
    async fn a_request_from_the_endpoint_fails_the_waiting_calls() {
        let (connection, mut endpoint) = connect();

        let call = tokio::spawn(async move { connection.call::<Value>("echo", ()).await });
        endpoint.next_request().await;
        let request = Request::new(RequestId::Number(7), "ask", Value::Null);
        let line = serde_json::to_string(&request).unwrap() + "\n";
        endpoint.writer.write_all(line.as_bytes()).await.unwrap();

        assert!(matches!(call.await.unwrap(), Err(CallError::Closed)));
    }

    #[tokio::test]
    async fn a_line_that_is_not_a_response_fails_the_waiting_calls() {
        let (connection, mut endpoint) = connect();

        let call = tokio::spawn(async move { connection.call::<Value>("echo", ()).await });
        endpoint.next_request().await;
        endpoint.writer.write_all(b"not json\n").await.unwrap();

        assert!(matches!(call.await.unwrap(), Err(CallError::Closed)));
    }

    #[tokio::test]
    async fn a_response_without_id_fails_the_waiting_calls() {
        let (connection, mut endpoint) = connect();

        let call = tokio::spawn(async move { connection.call::<Value>("echo", ()).await });
        endpoint.next_request().await;
        let response = Response::new(None, Err(ErrorObject::new(-32700, "parse error")));
        let line = serde_json::to_string(&response).unwrap() + "\n";
        endpoint.writer.write_all(line.as_bytes()).await.unwrap();

        assert!(matches!(call.await.unwrap(), Err(CallError::Closed)));
    }

    #[tokio::test]
    async fn call_fails_when_writing_to_the_endpoint_fails() {
        let (reader, _open_peer) = tokio::io::duplex(64);
        let (writer, closed_peer) = tokio::io::duplex(64);
        drop(closed_peer);
        let connection = Connection::over(reader, writer);

        let result =
            tokio::time::timeout(Duration::from_secs(5), connection.call::<Value>("echo", ()))
                .await
                .expect("the call hung after a failed write");

        assert!(matches!(result, Err(CallError::Closed)));
    }

    /// A runner that is stopping: it lets the probe in, closes the next connection before the
    /// handshake, and a new runner then answers on the same path.
    fn runner_replaced_after_the_probe(socket: &Path) -> thread::JoinHandle<()> {
        let stopping = std::os::unix::net::UnixListener::bind(socket).unwrap();
        let socket = socket.to_owned();
        thread::spawn(move || {
            drop(stopping.accept().unwrap());
            let closed_early = stopping.accept().unwrap();
            std::fs::remove_file(&socket).unwrap();
            let replacement = std::os::unix::net::UnixListener::bind(&socket).unwrap();
            drop(closed_early);
            drop(stopping);
            drop(replacement.accept().unwrap());
            answer_initialize(replacement.accept().unwrap().0);
        })
    }

    /// Answers the `initialize` request on `stream`, then the `lifetime/setKeepRunning` request.
    fn answer_initialize(stream: std::os::unix::net::UnixStream) {
        let initialize = InitializeResult {
            protocol_version: PROTOCOL_VERSION,
            server_name: RUNNER_NAME.into(),
        };
        let results = [serde_json::to_value(initialize).unwrap(), json!({})];
        answer_requests(stream, results.map(Ok));
    }

    /// Answers one request on `stream` with each of `results`, in order.
    fn answer_requests<const N: usize>(
        stream: std::os::unix::net::UnixStream,
        results: [Result<Value, ErrorObject>; N],
    ) {
        use std::io::{BufRead, Write};
        let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
        let mut writer = stream;
        for result in results {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let request: Request = serde_json::from_str(&line).unwrap();
            let response = Response::new(Some(request.id), result);
            writeln!(writer, "{}", serde_json::to_string(&response).unwrap()).unwrap();
        }
    }

    #[test]
    fn a_runner_of_another_version_is_outdated() {
        let other_version = ErrorObject::new(UNSUPPORTED_PROTOCOL_VERSION, "v2");
        let unknown_method = ErrorObject::new(METHOD_NOT_FOUND, "lifetime/setKeepRunning");
        let other_error = ErrorObject::new(-32001, "something else");

        let outdated = [&other_version, &unknown_method, &other_error].map(is_outdated);

        assert_eq!(outdated, [true, true, false]);
    }

    #[test]
    fn an_outdated_runner_is_reported_with_how_to_stop_it() {
        let error = outdated(
            Some(42),
            &ErrorObject::new(METHOD_NOT_FOUND, "unknown method"),
        );

        assert_eq!(error.kind(), io::ErrorKind::Unsupported);
        assert!(!is_worth_retrying(&error));
        assert!(error.to_string().contains("kill 42"));
    }

    #[test]
    fn only_a_runner_that_went_away_is_worth_a_second_try() {
        let kinds = [
            io::ErrorKind::NotFound,
            io::ErrorKind::ConnectionReset,
            io::ErrorKind::ConnectionAborted,
            io::ErrorKind::TimedOut,
            io::ErrorKind::PermissionDenied,
            io::ErrorKind::Unsupported,
            io::ErrorKind::InvalidData,
        ];

        let retried = kinds.map(|kind| is_worth_retrying(&io::Error::from(kind)));

        assert_eq!(retried, [true, true, true, false, false, false, false]);
    }

    #[tokio::test]
    async fn connect_with_retry_reaches_the_runner_that_replaces_a_stopping_one() {
        let dir = std::env::temp_dir().join(format!("hexe-rpc-retry-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let socket = dir.join(hexe_shared::RUNNER_SOCKET_FILE);
        let runner = runner_replaced_after_the_probe(&socket);

        let result = connect_with_retry(&socket, false).await;

        assert!(result.is_ok(), "{result:?}");
        runner.join().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn runtime_runs_futures_on_its_own_thread() {
        let runtime = Runtime::start().unwrap();
        let caller = thread::current().id();

        let output = runtime.spawn(async { thread::current().id() });

        assert_ne!(output.blocking_recv().unwrap(), caller);
    }

    #[test]
    fn failed_endpoint_drops_its_connection() {
        let runtime = Runtime::start().unwrap();
        let (client, _endpoint) = std::os::unix::net::UnixStream::pair().unwrap();
        let connection = runtime
            .spawn(async move {
                client.set_nonblocking(true).unwrap();
                Connection::open(UnixStream::from_std(client).unwrap())
            })
            .blocking_recv()
            .unwrap();
        let mut endpoint = Endpoint::connecting(RUNNER_NAME, false);
        endpoint.connected(connection);

        endpoint.failed("gone");

        assert_eq!(endpoint.status(), &EndpointStatus::Failed("gone".into()));
        assert!(endpoint.connection.is_none());
    }
}
