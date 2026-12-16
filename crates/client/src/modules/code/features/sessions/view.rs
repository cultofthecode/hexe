//! The main pane, with the new-session form or the output of the selected session, and the
//! session list in the sidebar.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gpui::{
    Action, AnyElement, App, AsyncApp, ClickEvent, Context, Div, Entity, FocusHandle, FontWeight,
    Hsla, IntoElement, KeyBinding, PathPromptOptions, Pixels, Render, SharedString, Window, div,
    prelude::*, px,
};
use hexe_shared::RUNNER_NAME;
use hexe_shared::protocol::sessions::SessionStartParams;
use rustcn::prelude::*;

use super::actions::{ChooseProjectFolder, ShowNewSessionForm, ShowSession, StartSession};
use super::handler::{self, SessionEvents, StartError, StartedSession};
use super::state::{
    OutputEntry, OutputKind, SLOW_START_AFTER, SessionStatus, SessionSummary, SessionsState,
    StartId, folder_name,
};
use crate::rpc::Endpoint;

/// The widest the composer and the output of a session get.
const CONTENT_WIDTH: Pixels = px(720.);

/// The tallest the first message field gets before its text scrolls.
const PROMPT_MAX_HEIGHT: Pixels = px(240.);

/// The key context of the new-session form, where secondary-enter starts the session.
const NEW_SESSION_CONTEXT: &str = "CodeNewSession";

/// The keys that show the new-session form, as the platform writes them.
const NEW_SESSION_KEYS: &str = if cfg!(target_os = "macos") {
    "⌘N"
} else {
    "Ctrl N"
};

/// The keys that start the session from the composer, as the platform writes them.
const START_SESSION_KEYS: &str = if cfg!(target_os = "macos") {
    "⌘↵"
} else {
    "Ctrl ↵"
};

/// Binds secondary-n to show the new-session form from anywhere in the window, and
/// secondary-enter to start the session from the form. The form shows through an app-level
/// handler on the state of `pane`, so the shortcut works wherever the focus is.
pub fn bind_keys(pane: &Entity<SessionsPaneView>, cx: &mut App) {
    let state = pane.read(cx).state.clone();
    cx.bind_keys([
        KeyBinding::new("secondary-n", ShowNewSessionForm, None),
        KeyBinding::new("secondary-enter", StartSession, Some(NEW_SESSION_CONTEXT)),
    ]);
    cx.on_action(move |_: &ShowNewSessionForm, cx| {
        state.update(cx, |state, cx| {
            state.select(None);
            cx.notify();
        })
    });
}

/// The form that starts a session: a project folder and a first message.
#[derive(Debug)]
pub struct NewSessionView {
    state: Entity<SessionsState>,
    runner: Entity<Endpoint>,
    project_path: Entity<InputState>,
    prompt: Entity<TextareaState>,
    folder_picker_open: bool,
    focus_handle: FocusHandle,
}

impl NewSessionView {
    /// An empty form that starts sessions on `runner` and redraws when `state` changes.
    pub fn new(
        state: Entity<SessionsState>,
        runner: Entity<Endpoint>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self {
            state,
            runner,
            project_path: cx.new(InputState::new),
            prompt: cx.new(TextareaState::new),
            folder_picker_open: false,
            focus_handle: cx.focus_handle(),
        }
    }

    /// Validates the form, asks the runner to start the session in the background and shows the
    /// outcome.
    fn start_session(&mut self, _: &StartSession, _: &mut Window, cx: &mut Context<Self>) {
        let params = match self.validated_form(cx) {
            Ok(params) => params,
            Err(error) => return self.update_state(cx, |state| state.show_error(error)),
        };
        if let Some(start) = self.update_state(cx, SessionsState::begin_start) {
            self.start_in_background(start, params, cx);
            self.mark_slow_after_a_while(start, cx);
        }
    }

    /// The params of `sessions/start` for what the form holds.
    fn validated_form(&self, cx: &App) -> Result<SessionStartParams, handler::InvalidInput> {
        let project_path = self.project_path.read(cx).text();
        let prompt = self.prompt.read(cx).text();
        handler::validate(&project_path, &prompt)
    }

    /// Asks the runner to start the session with `params` and shows the outcome when it
    /// answers, however long that takes. A started session clears the first message, so a second
    /// send does not start the same session again. Then shows the session's events as they
    /// arrive.
    fn start_in_background(
        &self,
        start: StartId,
        params: SessionStartParams,
        cx: &mut Context<Self>,
    ) {
        let connection = self.runner.read(cx).connection().cloned();
        let (state, prompt) = (self.state.clone(), self.prompt.clone());
        cx.spawn(async move |_, cx| {
            let started = handler::start_session(connection, &params).await;
            if let Some(events) = apply_start(&state, start, params, started, cx) {
                prompt.update(cx, |prompt, cx| prompt.set_text("", cx)).ok();
                show_events(&state, events, cx).await;
            }
        })
        .detach();
    }

    /// Says that the runner is slow if it has not answered `start` after [`SLOW_START_AFTER`].
    fn mark_slow_after_a_while(&self, start: StartId, cx: &mut Context<Self>) {
        let state = self.state.clone();
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(SLOW_START_AFTER).await;
            state
                .update(cx, |state, cx| {
                    state.mark_slow(start);
                    cx.notify();
                })
                .ok();
        })
        .detach();
    }

    /// Closes the folder picker, opens the system dialog for folders and puts the chosen folder
    /// in the form. Shows the error when the dialog cannot open.
    fn choose_project_folder(
        &mut self,
        _: &ChooseProjectFolder,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_folder_picker_open(false, cx);
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose".into()),
        });
        let (input, state) = (self.project_path.clone(), self.state.clone());
        cx.spawn(async move |_, cx| {
            let Ok(chosen) = chosen.await else {
                return;
            };
            cx.update(|cx| apply_chosen_folder(chosen, &input, &state, cx))
                .ok();
        })
        .detach();
    }

    /// Opens or closes the popover that picks the project folder.
    fn set_folder_picker_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.folder_picker_open = open;
        cx.notify();
    }

    /// Changes the shared state and redraws its views.
    fn update_state<R>(
        &self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut SessionsState) -> R,
    ) -> R {
        self.state.update(cx, |state, cx| {
            let changed = change(state);
            cx.notify();
            changed
        })
    }

    /// A click handler that dispatches `action` to this view.
    fn dispatch<A: Action>(
        &self,
        action: A,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + use<A> {
        let focus_handle = self.focus_handle.clone();
        move |_, window, cx| focus_handle.dispatch_action(&action, window, cx)
    }

    /// The chip that shows the project folder and opens the folder picker.
    fn folder_chip(&self, cx: &Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let label = folder_chip_label(&self.project_path.read(cx).text());
        Popover::new()
            .id("project-folder")
            .open(self.folder_picker_open)
            .on_open_change(move |open, _, cx| {
                view.update(cx, |view, cx| view.set_folder_picker_open(open, cx))
            })
            .trigger(
                Button::new()
                    .id("project-folder-chip")
                    .variant(ButtonVariant::Outline)
                    .size(ButtonSize::Small)
                    .rounded_full()
                    .expanded(self.folder_picker_open)
                    .icon_start(IconName::Folder)
                    .child(label),
            )
            .child(
                PopoverContent::new()
                    .align(PopoverAlign::Start)
                    .w(px(400.))
                    .child(PopoverTitle::new().child("Project folder"))
                    .child(self.folder_picker()),
            )
    }

    /// The content of the folder picker: a text input for the path and the button that opens
    /// the folder dialog.
    fn folder_picker(&self) -> impl IntoElement {
        div()
            .flex()
            .gap_2()
            .child(
                Input::new()
                    .id("project-path")
                    .state(&self.project_path)
                    .placeholder("/path/to/project")
                    .flex_1(),
            )
            .child(
                Button::new()
                    .id("choose-project-folder")
                    .variant(ButtonVariant::Outline)
                    .icon_start(IconName::FolderOpen)
                    .on_click(self.dispatch(ChooseProjectFolder))
                    .child("Choose…"),
            )
    }

    /// The box with the first message and the button that starts the session.
    fn composer(&self, is_starting: bool) -> impl IntoElement {
        InputGroup::new()
            .child(
                InputGroupTextarea::new()
                    .id("prompt")
                    .state(&self.prompt)
                    .placeholder("What should Claude Code do?")
                    .p_3()
                    .max_h(PROMPT_MAX_HEIGHT),
            )
            .child(
                InputGroupAddon::new()
                    .align(InputGroupAddonAlign::BlockEnd)
                    .child(Kbd::new().ml_auto().mr_2().child(START_SESSION_KEYS))
                    .child(self.start_button(is_starting)),
            )
    }

    /// The button that starts the session, with a spinner while the runner starts it.
    fn start_button(&self, is_starting: bool) -> impl IntoElement {
        let content = if is_starting {
            Spinner::new().into_any_element()
        } else {
            Icon::new(IconName::ArrowUp).into_any_element()
        };
        InputGroupButton::new()
            .id("start-session")
            .size(InputGroupButtonSize::IconSmall)
            .variant(ButtonVariant::Primary)
            .rounded_full()
            .disabled(is_starting)
            .on_click(self.dispatch(StartSession))
            .child(content)
    }
}

/// The label of the project folder chip: the name of the folder in `path`, or a call to choose
/// one while `path` is blank.
fn folder_chip_label(path: &str) -> String {
    if path.trim().is_empty() {
        return "Choose folder".to_owned();
    }
    folder_name(path).to_owned()
}

/// Ends `start` on `state` with the runner's answer, and hands back the events of the session it
/// started.
fn apply_start(
    state: &Entity<SessionsState>,
    start: StartId,
    params: SessionStartParams,
    started: Result<StartedSession, StartError>,
    cx: &mut AsyncApp,
) -> Option<SessionEvents> {
    let (result, events) = match started {
        Ok(started) => (Ok(started.result), Some(started.events)),
        Err(error) => (Err(error), None),
    };
    state
        .update(cx, |state, cx| {
            state.apply_start_result(start, params, result);
            cx.notify();
        })
        .ok()?;
    events
}

/// Adds each event of the session to `state` as it arrives, until its agent exits or the
/// connection closes.
async fn show_events(state: &Entity<SessionsState>, mut events: SessionEvents, cx: &mut AsyncApp) {
    while let Some(event) = events.next().await {
        let applied = state.update(cx, |state, cx| {
            state.apply_event(events.session_id(), event.kind);
            cx.notify();
        });
        if applied.is_err() {
            return;
        }
    }
    state
        .update(cx, |state, cx| {
            state.end_events(events.session_id());
            cx.notify();
        })
        .ok();
}

/// Puts the folder chosen in the dialog into `input`, or shows on `state` why it cannot. A
/// cancelled dialog changes nothing.
fn apply_chosen_folder(
    chosen: gpui::Result<Option<Vec<PathBuf>>>,
    input: &Entity<InputState>,
    state: &Entity<SessionsState>,
    cx: &mut App,
) {
    let folder = match chosen {
        Ok(paths) => paths.and_then(|paths| paths.into_iter().next()),
        Err(error) => {
            let message = format!("Cannot open the folder dialog: {error}. Type the path instead.");
            return show_error(state, message, cx);
        }
    };
    let Some(folder) = folder else { return };
    match folder_text(&folder) {
        Ok(text) => input.update(cx, |input, cx| input.set_text(text, cx)),
        Err(message) => show_error(state, message, cx),
    }
}

/// The path of `folder` as text. Fails for a path that is not valid UTF-8, because
/// `sessions/start` carries the path as a string and a lossy copy would name another folder.
fn folder_text(folder: &Path) -> Result<String, String> {
    folder.to_str().map(str::to_owned).ok_or_else(|| {
        format!(
            "Hexe cannot use {} because its path is not valid UTF-8.",
            folder.display()
        )
    })
}

/// Shows `message` on `state` and redraws its views.
fn show_error(state: &Entity<SessionsState>, message: String, cx: &mut App) {
    state.update(cx, |state, cx| {
        state.show_error(message);
        cx.notify();
    });
}

/// The notice that the runner has not answered the start yet, and why Send stays off.
fn slow_start_alert() -> impl IntoElement {
    Alert::new()
        .icon(Icon::new(IconName::Clock))
        .title(format!("Still waiting for {RUNNER_NAME}"))
        .description(format!(
            "{RUNNER_NAME} has not answered for {} seconds. The session shows in the sidebar once it starts. Sending stays off until then, because a new start would wait behind this one and could start the same session twice.",
            SLOW_START_AFTER.as_secs()
        ))
}

/// The alert that says why the session did not start.
fn error_alert(error: SharedString) -> impl IntoElement {
    Alert::new()
        .variant(AlertVariant::Destructive)
        .icon(Icon::new(IconName::CircleAlert))
        .title("Cannot start the session")
        .description(error)
}

impl Render for NewSessionView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.state.read(cx);
        let (is_starting, is_slow, error) =
            (state.is_starting(), state.is_slow(), state.error.clone());
        let heading = div()
            .text_center()
            .text_size(cx.theme().text_3xl)
            .font_weight(FontWeight::SEMIBOLD)
            .child("Let's ship something");
        div()
            .track_focus(&self.focus_handle)
            .key_context(NEW_SESSION_CONTEXT)
            .on_action(cx.listener(Self::start_session))
            .on_action(cx.listener(Self::choose_project_folder))
            .id("new-session")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .items_center()
            .p_8()
            .child(
                div()
                    .my_auto()
                    .flex()
                    .flex_col()
                    .gap_6()
                    .w_full()
                    .max_w(CONTENT_WIDTH)
                    .child(heading)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(div().flex().child(self.folder_chip(cx)))
                            .child(self.composer(is_starting)),
                    )
                    .children(is_slow.then(slow_start_alert))
                    .children(error.map(error_alert)),
            )
    }
}

/// The list of started sessions in the sidebar. Clicking a session shows its output in the main
/// pane.
#[derive(Debug)]
pub struct SessionListView {
    state: Entity<SessionsState>,
    focus_handle: FocusHandle,
}

impl SessionListView {
    /// The list of the sessions in `state`, redrawn when it changes.
    pub fn new(state: Entity<SessionsState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self {
            state,
            focus_handle: cx.focus_handle(),
        }
    }

    /// Shows the output of the session in the main pane.
    fn show_session(&mut self, action: &ShowSession, _: &mut Window, cx: &mut Context<Self>) {
        let id = action.session_id.clone();
        self.state.update(cx, |state, cx| {
            state.select(Some(id));
            cx.notify();
        });
    }

    /// A click handler that dispatches `action` to this view.
    fn dispatch<A: Action>(
        &self,
        action: A,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + use<A> {
        let focus_handle = self.focus_handle.clone();
        move |_, window, cx| focus_handle.dispatch_action(&action, window, cx)
    }

    /// The sidebar item of a session: the project name, with the first message below it. It is
    /// marked while the main pane shows the session.
    fn session_item(&self, session: &SessionSummary, is_selected: bool, cx: &App) -> AnyElement {
        let show = ShowSession {
            session_id: session.id.clone(),
        };
        session_item(session, cx)
            .is_active(is_selected)
            .on_click(self.dispatch(show))
            .into_any_element()
    }

    /// The row that shows the new-session form, with its shortcut.
    fn new_session_button(&self) -> impl IntoElement {
        SidebarMenuButton::new()
            .id("show-new-session-form")
            .on_click(self.dispatch(ShowNewSessionForm))
            .child(Icon::new(IconName::Plus))
            .child(div().flex_1().child("New Session"))
            .child(Kbd::new().child(NEW_SESSION_KEYS))
    }
}

/// The sidebar button of a session: its status, and the project name with the first message
/// below it.
fn session_item(session: &SessionSummary, cx: &App) -> SidebarMenuButton {
    SidebarMenuButton::new()
        .id(SharedString::from(format!("session-{}", session.id)))
        .size(SidebarMenuButtonSize::Large)
        .child(status_marker(session, cx))
        .child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .child(div().truncate().child(session.project_name().to_owned()))
                .child(
                    div()
                        .truncate()
                        .text_size(cx.theme().text_xs)
                        .text_color(cx.theme().muted_foreground)
                        .child(first_line(&session.prompt)),
                ),
        )
}

/// A spinner while the session runs, a muted dot once it ended well, and a red dot when it
/// failed, was stopped or lost its runner.
fn status_marker(session: &SessionSummary, cx: &App) -> AnyElement {
    let theme = cx.theme();
    match session.status {
        SessionStatus::Running => Spinner::new()
            .id(SharedString::from(format!(
                "session-spinner-{}",
                session.id
            )))
            .into_any_element(),
        SessionStatus::Exited(Some(0)) => status_dot(theme.muted_foreground),
        SessionStatus::Exited(_) | SessionStatus::Disconnected => status_dot(theme.destructive),
    }
}

/// A small dot of `color`, centered in the space of an icon.
fn status_dot(color: Hsla) -> AnyElement {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size_4()
        .child(div().size_1p5().rounded_full().bg(color))
        .into_any_element()
}

/// The first line of `text` that is not blank, trimmed.
fn first_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
        .to_owned()
}

impl Render for SessionListView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.state.read(cx);
        let sessions = &state.sessions;
        let items: Vec<_> = sessions
            .iter()
            .map(|session| {
                let is_selected = state.selected.as_ref() == Some(&session.id);
                SidebarMenuItem::new().child(self.session_item(session, is_selected, cx))
            })
            .collect();
        let empty = sessions.is_empty().then(|| {
            div()
                .px_2()
                .text_size(cx.theme().text_sm)
                .text_color(cx.theme().muted_foreground)
                .child("No sessions yet")
        });
        div()
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::show_session))
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(SidebarHeader::new().child(
                SidebarMenu::new().child(SidebarMenuItem::new().child(self.new_session_button())),
            ))
            .child(
                SidebarContent::new().child(
                    SidebarGroup::new()
                        .child(SidebarGroupLabel::new().child("Sessions"))
                        .child(SidebarMenu::new().children(items))
                        .children(empty),
                ),
            )
    }
}

/// The main pane of Hexe Code: the output of the selected session, or the new-session form when
/// no session is selected.
#[derive(Debug)]
pub struct SessionsPaneView {
    state: Entity<SessionsState>,
    form: Entity<NewSessionView>,
    output: Entity<SessionOutputView>,
}

impl SessionsPaneView {
    /// The pane that switches between `form` and `output` when the selection in `state` changes.
    pub fn new(
        state: Entity<SessionsState>,
        form: Entity<NewSessionView>,
        output: Entity<SessionOutputView>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self {
            state,
            form,
            output,
        }
    }
}

impl Render for SessionsPaneView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.state.read(cx).selected_session().is_some() {
            self.output.clone().into_any_element()
        } else {
            self.form.clone().into_any_element()
        }
    }
}

/// The live output of the selected session, and how it ended.
#[derive(Debug)]
pub struct SessionOutputView {
    state: Entity<SessionsState>,
    scrollers: HashMap<String, Entity<MessageScrollerState>>,
}

impl SessionOutputView {
    /// The output of the session selected in `state`, redrawn when it changes.
    pub fn new(state: Entity<SessionsState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self {
            state,
            scrollers: HashMap::new(),
        }
    }

    /// The scroll state of the output of the session `id`, created on first use. It follows new
    /// output while the reader is at the bottom.
    fn scroller(&mut self, id: &str, cx: &mut Context<Self>) -> Entity<MessageScrollerState> {
        self.scrollers
            .entry(id.to_owned())
            .or_insert_with(|| cx.new(|_| MessageScrollerState::new().auto_scroll(true)))
            .clone()
    }
}

impl Render for SessionOutputView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(id) = self.state.read(cx).selected.clone() else {
            return div().into_any_element();
        };
        let scroller = self.scroller(&id, cx);
        let Some(session) = self.state.read(cx).selected_session() else {
            return div().into_any_element();
        };
        let prompt = output_item(prompt_message(&session.prompt));
        let rows: Vec<_> = std::iter::once(prompt)
            .chain(
                session
                    .output
                    .iter()
                    .map(|entry| output_item(output_row(entry, cx))),
            )
            .chain(end_alert(session.status).map(output_item))
            .collect();
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(session_header(session, cx))
            .child(
                div().flex_1().min_h_0().child(
                    MessageScroller::new()
                        .state(&scroller)
                        .child(MessageScrollerContent::new().p_6().gap_3().children(rows))
                        .child(MessageScrollerButton::new()),
                ),
            )
            .into_any_element()
    }
}

/// The header of a session's output: the project name, and whether the session still runs.
fn session_header(session: &SessionSummary, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap_3()
        .px_6()
        .py_3()
        .border_b_1()
        .border_color(theme.border)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .child(session.project_name().to_owned()),
        )
        .child(status_badge(session.status))
}

/// The badge that says whether the session still runs.
fn status_badge(status: SessionStatus) -> Badge {
    match status {
        SessionStatus::Running => Badge::new()
            .variant(BadgeVariant::Secondary)
            .spinner_start(Spinner::new())
            .child("Running"),
        SessionStatus::Disconnected => Badge::new()
            .variant(BadgeVariant::Outline)
            .child("Connection lost"),
        SessionStatus::Exited(_) => Badge::new().variant(BadgeVariant::Outline).child("Ended"),
    }
}

/// A row of the output with `child` in a column centered in the pane, at most
/// [`CONTENT_WIDTH`] wide. The column grows from a zero basis, so its content wraps at the
/// width of the pane, not at the width of its text.
fn output_item(child: impl IntoElement) -> MessageScrollerItem {
    MessageScrollerItem::new()
        .flex()
        .justify_center()
        .child(div().flex_1().min_w_0().max_w(CONTENT_WIDTH).child(child))
}

/// The first message of a session, as the user's message at the end of the conversation.
fn prompt_message(prompt: &str) -> impl IntoElement {
    Message::new().align(MessageAlign::End).child(
        Bubble::new()
            .align(BubbleAlign::End)
            .variant(BubbleVariant::Secondary)
            .child(BubbleContent::new().child(prompt.to_owned())),
    )
}

/// One entry of a session's output. Subagent entries are indented below the main agent's.
fn output_row(entry: &OutputEntry, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let text = entry.text.clone();
    let row = match entry.kind {
        OutputKind::Message => div().text_size(theme.text_sm).child(text),
        OutputKind::ToolCall => tool_call_row(text, theme),
        OutputKind::Notice => div()
            .text_size(theme.text_xs)
            .text_color(theme.muted_foreground)
            .child(text),
        OutputKind::Error => div()
            .text_size(theme.text_sm)
            .text_color(theme.destructive)
            .child(text),
    };
    if entry.from_subagent {
        row.ml_4().pl_3().border_l_2().border_color(theme.border)
    } else {
        row
    }
}

/// A compact muted row in the mono font with a terminal icon, for a tool call, cut to one line.
fn tool_call_row(text: String, theme: &Theme) -> Div {
    div()
        .flex()
        .items_start()
        .gap_2()
        .text_size(theme.text_xs)
        .font_family(theme.font_mono.clone())
        .text_color(theme.muted_foreground)
        .child(
            Icon::new(IconName::Terminal)
                .size_3p5()
                .flex_none()
                .mt_0p5(),
        )
        .child(div().flex_1().min_w_0().truncate().child(text))
}

/// The alert at the end of the output that says how the session ended, or `None` while it runs.
fn end_alert(status: SessionStatus) -> Option<Alert> {
    let text = end_text(status)?;
    let alert = Alert::new().title(text);
    Some(match status {
        SessionStatus::Exited(Some(0)) => alert.icon(Icon::new(IconName::CircleCheck)),
        _ => alert
            .variant(AlertVariant::Destructive)
            .icon(Icon::new(IconName::CircleX)),
    })
}

/// How the session ended, in words, or `None` while it runs.
fn end_text(status: SessionStatus) -> Option<String> {
    match status {
        SessionStatus::Running => None,
        SessionStatus::Exited(Some(0)) => Some("The session ended.".to_owned()),
        SessionStatus::Exited(Some(code)) => {
            Some(format!("The session ended with exit code {code}."))
        }
        SessionStatus::Exited(None) => Some("The session was stopped by a signal.".to_owned()),
        SessionStatus::Disconnected => Some(format!(
            "The connection to {RUNNER_NAME} closed, so Hexe cannot show the rest of this session."
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_text_keeps_a_utf8_path_as_it_is() {
        assert_eq!(
            folder_text(Path::new("/projects/ hexe ")).unwrap(),
            "/projects/ hexe "
        );
    }

    #[test]
    fn folder_text_rejects_a_path_that_is_not_utf8() {
        use std::os::unix::ffi::OsStrExt;
        let folder = Path::new(std::ffi::OsStr::from_bytes(b"/projects/caf\xe9"));

        assert!(folder_text(folder).is_err());
    }

    #[test]
    fn end_text_names_a_failed_exit_code() {
        assert_eq!(
            end_text(SessionStatus::Exited(Some(2))).unwrap(),
            "The session ended with exit code 2."
        );
    }

    #[test]
    fn end_text_is_none_while_the_session_runs() {
        assert_eq!(end_text(SessionStatus::Running), None);
    }

    #[test]
    fn folder_chip_label_is_the_name_of_the_folder() {
        assert_eq!(folder_chip_label("/projects/hexe"), "hexe");
    }

    #[test]
    fn folder_chip_label_asks_for_a_folder_while_the_path_is_blank() {
        assert_eq!(folder_chip_label("  "), "Choose folder");
    }

    #[test]
    fn first_line_skips_blank_lines_and_trims() {
        assert_eq!(
            first_line("\n   \n    Fix the build  \nthen test"),
            "Fix the build"
        );
    }
}
