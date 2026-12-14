//! The window, the module rail, the active module, the layout and the global keybindings. The
//! shell knows modules only through [`Module`] and holds no feature logic.

mod runner_status;

use std::fmt::Debug;

use gpui::{
    AnyElement, AnyView, App, Bounds, Context, Entity, FontWeight, IntoElement, KeyBinding, Pixels,
    Render, SharedString, TitlebarOptions, Window, WindowBounds, WindowOptions, div, prelude::*,
    px, size,
};
use hexe_shared::APP_NAME;
use rustcn::prelude::*;

use tokio::signal::unix::{Signal, SignalKind, signal};
use tokio::sync::oneshot;

use crate::rpc::{Endpoint, Runtime};

gpui::actions!(shell, [Quit]);

/// The exit status when a second termination signal ends the process.
const EXIT_ON_SECOND_SIGNAL: i32 = 1;

/// The width of the module rail.
const RAIL_WIDTH: Pixels = px(48.);

/// The height of the header above the main pane and of the status bar.
const HEADER_HEIGHT: Pixels = px(48.);

/// What the shell needs from a module: its place on the rail, its sidebar and its main pane.
/// Each module's root implements it.
pub trait Module: Debug {
    /// The name shown on the rail and above the main pane.
    fn name(&self) -> SharedString;

    /// The icon of the module on the rail.
    fn icon(&self) -> IconName;

    /// The content of the module's sidebar.
    fn sidebar(&self, window: &mut Window, cx: &mut App) -> AnyElement;

    /// The content of the module's main pane.
    fn main_pane(&self, window: &mut Window, cx: &mut App) -> AnyElement;
}

/// Opens the app window with `modules` on the rail, `rail_footer` at the bottom of the rail and
/// the status of `runner`. Closing the window or cmd-q / ctrl-q quits the app.
pub fn open_window(
    modules: Vec<Box<dyn Module>>,
    rail_footer: AnyView,
    runner: Entity<Endpoint>,
    cx: &mut App,
) {
    bind_keys(cx);
    cx.open_window(window_options(cx), |_, cx| {
        cx.new(|cx| Shell::new(modules, rail_footer, runner, cx))
    })
    .expect("cannot open the window");
    cx.on_window_closed(|cx| cx.quit()).detach();
}

/// Binds the global shortcuts; `secondary` is cmd on macOS and ctrl on Linux.
fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("secondary-q", Quit, None)]);
    cx.on_action(|_: &Quit, cx| cx.quit());
}

/// Quits the app on the first SIGINT, SIGTERM or SIGHUP, so the quit hooks run, for example when
/// the user presses Ctrl-C in the terminal that runs the app. A second signal exits the process at
/// once, in case the quit stalls. The handlers are installed before this returns, so call it
/// before the runner starts.
pub fn quit_on_termination_signal(cx: &mut App) {
    let runtime = cx.global::<Runtime>();
    let signals = match runtime.enter(TerminationSignals::install) {
        Ok(signals) => signals,
        Err(error) => return eprintln!("cannot handle termination signals: {error}"),
    };
    let (first_signal, signalled) = oneshot::channel();
    runtime.spawn(exit_on_second_signal(signals, first_signal));
    cx.spawn(async move |cx| {
        if signalled.await.is_ok() {
            cx.update(|cx| cx.quit()).ok();
        }
    })
    .detach();
}

/// Reports the first termination signal through `first_signal`, then exits the process on the
/// next one. Runs on the [`Runtime`].
async fn exit_on_second_signal(mut signals: TerminationSignals, first_signal: oneshot::Sender<()>) {
    signals.next().await;
    first_signal.send(()).ok();
    signals.next().await;
    std::process::exit(EXIT_ON_SECOND_SIGNAL);
}

/// The process's handlers for SIGINT, SIGTERM and SIGHUP.
#[derive(Debug)]
struct TerminationSignals {
    interrupt: Signal,
    terminate: Signal,
    hangup: Signal,
}

impl TerminationSignals {
    /// Installs the handlers. Must be called inside the [`Runtime`]'s context.
    fn install() -> std::io::Result<Self> {
        Ok(Self {
            interrupt: signal(SignalKind::interrupt())?,
            terminate: signal(SignalKind::terminate())?,
            hangup: signal(SignalKind::hangup())?,
        })
    }

    /// Resolves when the process gets one of the signals.
    async fn next(&mut self) {
        tokio::select! {
            _ = self.interrupt.recv() => {}
            _ = self.terminate.recv() => {}
            _ = self.hangup.recv() => {}
        }
    }
}

/// A window centered on the screen, titled with the app name.
fn window_options(cx: &App) -> WindowOptions {
    let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(APP_NAME.into()),
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// The root view: the module rail, the active module and the status bar.
#[derive(Debug)]
struct Shell {
    modules: Vec<Box<dyn Module>>,
    rail_footer: AnyView,
    active: usize,
    sidebar_open: bool,
    runner: Entity<Endpoint>,
}

impl Shell {
    /// Shows the first module and redraws whenever the runner's status changes.
    fn new(
        modules: Vec<Box<dyn Module>>,
        rail_footer: AnyView,
        runner: Entity<Endpoint>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&runner, |_, _, cx| cx.notify()).detach();
        Self {
            modules,
            rail_footer,
            active: 0,
            sidebar_open: true,
            runner,
        }
    }

    /// Shows the module at `index`.
    fn activate(&mut self, index: usize, cx: &mut Context<Self>) {
        self.active = index;
        cx.notify();
    }

    /// Opens or collapses the sidebar of the active module.
    fn set_sidebar_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.sidebar_open = open;
        cx.notify();
    }

    /// The narrow column with one button per module, and the rail footer at the bottom.
    fn rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let buttons: Vec<_> = (0..self.modules.len())
            .map(|index| self.rail_button(index, cx))
            .collect();
        Sidebar::new()
            .collapsible(SidebarCollapsible::None)
            .width(RAIL_WIDTH)
            .border_r_1()
            .border_color(cx.theme().sidebar_border)
            .child(
                SidebarContent::new()
                    .child(SidebarGroup::new().child(SidebarMenu::new().children(buttons))),
            )
            .child(SidebarFooter::new().child(self.rail_footer.clone()))
    }

    /// The rail button of the module at `index`, with its name in a tooltip.
    fn rail_button(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let module = &self.modules[index];
        let button = SidebarMenuButton::new()
            .id(("rail", index))
            .is_active(index == self.active)
            .on_click(cx.listener(move |shell, _, _, cx| shell.activate(index, cx)))
            .child(Icon::new(module.icon()));
        SidebarMenuItem::new()
            .child(
                Tooltip::new()
                    .id(("rail-tooltip", index))
                    .side(TooltipSide::Right)
                    .trigger(button)
                    .child(module.name()),
            )
            .into_any_element()
    }

    /// The active module: its sidebar, and its main pane below a header.
    fn active_module(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let module = &self.modules[self.active];
        let shell = cx.entity();
        SidebarProvider::new()
            .flex_1()
            .min_w_0()
            .open(self.sidebar_open)
            .on_open_change(move |open, _, cx| {
                shell.update(cx, |shell, cx| shell.set_sidebar_open(open, cx))
            })
            .sidebar(Sidebar::new().child(module.sidebar(window, cx)))
            .child(
                SidebarInset::new()
                    .child(module_header(module.name(), cx))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .child(module.main_pane(window, cx)),
                    ),
            )
    }

    /// The bar at the bottom of the window with the runner's status.
    fn status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(HEADER_HEIGHT / 1.5)
            .px_3()
            .border_t_1()
            .border_color(theme.border)
            .bg(theme.sidebar)
            .text_size(theme.text_xs)
            .text_color(theme.muted_foreground)
            .child(runner_status::view(self.runner.read(cx)))
    }
}

/// The header above the main pane: the sidebar toggle and the module name.
fn module_header(name: SharedString, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap_2()
        .h(HEADER_HEIGHT)
        .px_4()
        .border_b_1()
        .border_color(theme.border)
        .child(SidebarTrigger::new())
        .child(
            Separator::new()
                .orientation(SeparatorOrientation::Vertical)
                .h_4(),
        )
        .child(
            div()
                .text_size(theme.text_base)
                .font_weight(FontWeight::MEDIUM)
                .child(name),
        )
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (background, foreground, font) =
            (theme.background, theme.foreground, theme.font_sans.clone());
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(background)
            .text_color(foreground)
            .font_family(font)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.rail(cx))
                    .child(self.active_module(window, cx)),
            )
            .child(self.status_bar(cx))
    }
}
