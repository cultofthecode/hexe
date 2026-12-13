//! The new-session form in the main pane and the session list in the sidebar.

use gpui::{
    Action, App, ClickEvent, Context, Entity, FocusHandle, FontWeight, IntoElement,
    PathPromptOptions, Pixels, Render, SharedString, Window, div, prelude::*, px,
};
use hexe_shared::protocol::sessions::SessionStartParams;
use rustcn::prelude::*;

use super::actions::{ChooseProjectFolder, StartSession};
use super::handler;
use super::state::{SessionSummary, SessionsState};
use crate::rpc::Endpoint;

/// The widest the new-session form gets.
const FORM_WIDTH: Pixels = px(560.);

/// The form that starts a session: a project folder and a first message.
#[derive(Debug)]
pub struct NewSessionView {
    state: Entity<SessionsState>,
    runner: Entity<Endpoint>,
    project_path: Entity<InputState>,
    prompt: Entity<TextareaState>,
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
        if self.update_state(cx, SessionsState::begin_start) {
            self.start_in_background(params, cx);
        }
    }

    /// The params of `sessions/start` for what the form holds.
    fn validated_form(&self, cx: &App) -> Result<SessionStartParams, handler::InvalidInput> {
        let project_path = self.project_path.read(cx).text();
        let prompt = self.prompt.read(cx).text();
        handler::validate(&project_path, &prompt)
    }

    /// Asks the runner to start the session with `params` and shows the outcome when it
    /// answers.
    fn start_in_background(&self, params: SessionStartParams, cx: &mut Context<Self>) {
        let connection = self.runner.read(cx).connection().cloned();
        let state = self.state.clone();
        cx.spawn(async move |_, cx| {
            let result = handler::start_session(connection, &params).await;
            state
                .update(cx, |state, cx| {
                    state.apply_start_result(params, result);
                    cx.notify();
                })
                .ok();
        })
        .detach();
    }

    /// Opens the system dialog for folders and puts the chosen folder in the form.
    fn choose_project_folder(
        &mut self,
        _: &ChooseProjectFolder,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose".into()),
        });
        let input = self.project_path.clone();
        cx.spawn(async move |_, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let Some(folder) = paths.first() else {
                return;
            };
            let text = folder.to_string_lossy().into_owned();
            input.update(cx, |input, cx| input.set_text(text, cx)).ok();
        })
        .detach();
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

    /// The project folder field: a text input and the button that opens the folder dialog.
    fn project_path_field(&self) -> impl IntoElement {
        Field::new()
            .child(FieldLabel::new().child("Project folder"))
            .child(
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
                            .child("Choose"),
                    ),
            )
    }

    /// The first message field.
    fn prompt_field(&self) -> impl IntoElement {
        Field::new()
            .child(FieldLabel::new().child("First message"))
            .child(
                Textarea::new()
                    .id("prompt")
                    .state(&self.prompt)
                    .placeholder("What should Claude Code do?"),
            )
    }

    /// The button that starts the session, with a spinner while the runner starts it.
    fn start_button(&self, is_starting: bool) -> impl IntoElement {
        let button = Button::new()
            .id("start-session")
            .disabled(is_starting)
            .on_click(self.dispatch(StartSession))
            .child("Start session");
        if is_starting {
            button.spinner_start(Spinner::new())
        } else {
            button.icon_start(IconName::SquareTerminal)
        }
    }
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
        let (is_starting, error) = (state.is_starting, state.error.clone());
        let theme = cx.theme();
        div()
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::start_session))
            .on_action(cx.listener(Self::choose_project_folder))
            .size_full()
            .flex()
            .justify_center()
            .p_8()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_6()
                    .w_full()
                    .max_w(FORM_WIDTH)
                    .child(
                        div()
                            .text_size(theme.text_lg)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Start a session"),
                    )
                    .child(
                        FieldGroup::new()
                            .child(self.project_path_field())
                            .child(self.prompt_field()),
                    )
                    .children(error.map(error_alert))
                    .child(div().flex().child(self.start_button(is_starting))),
            )
    }
}

/// The list of started sessions in the sidebar.
#[derive(Debug)]
pub struct SessionListView {
    state: Entity<SessionsState>,
}

impl SessionListView {
    /// The list of the sessions in `state`, redrawn when it changes.
    pub fn new(state: Entity<SessionsState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self { state }
    }
}

/// The sidebar item of the session at `index`: the project name, with the first message in a
/// tooltip.
fn session_item(index: usize, session: &SessionSummary) -> impl IntoElement {
    SidebarMenuItem::new().child(
        SidebarMenuButton::new()
            .id(("session", index))
            .tooltip(session.prompt.clone())
            .child(Icon::new(IconName::SquareTerminal))
            .child(div().truncate().child(session.project_name().to_owned())),
    )
}

impl Render for SessionListView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sessions = &self.state.read(cx).sessions;
        let items: Vec<_> = sessions
            .iter()
            .enumerate()
            .map(|(index, session)| session_item(index, session))
            .collect();
        let empty = sessions.is_empty().then(|| {
            div()
                .px_2()
                .text_size(cx.theme().text_sm)
                .text_color(cx.theme().muted_foreground)
                .child("No sessions yet")
        });
        SidebarContent::new().child(
            SidebarGroup::new()
                .child(SidebarGroupLabel::new().child("Sessions"))
                .child(SidebarMenu::new().children(items))
                .children(empty),
        )
    }
}
