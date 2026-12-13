//! The status of the runner connection in the status bar.

use gpui::{IntoElement, SharedString, div, prelude::*};
use rustcn::prelude::*;

use crate::rpc::{Endpoint, EndpointStatus};

/// A badge with the status of `endpoint`, followed by the reason when it is not connected.
pub(super) fn view(endpoint: &Endpoint) -> impl IntoElement {
    let label = label(endpoint);
    let badge = match endpoint.status() {
        EndpointStatus::Connecting => Badge::new()
            .variant(BadgeVariant::Outline)
            .spinner_start(Spinner::new()),
        EndpointStatus::Connected => Badge::new()
            .variant(BadgeVariant::Secondary)
            .icon_start(IconName::CircleCheck),
        EndpointStatus::Failed(_) => Badge::new()
            .variant(BadgeVariant::Destructive)
            .icon_start(IconName::CircleAlert),
    };
    div()
        .flex()
        .items_center()
        .gap_2()
        .min_w_0()
        .child(badge.child(label))
        .children(reason(endpoint.status()).map(|reason| div().truncate().child(reason)))
}

/// The text of the status badge.
fn label(endpoint: &Endpoint) -> SharedString {
    let name = endpoint.name();
    match endpoint.status() {
        EndpointStatus::Connecting => format!("Connecting to {name}"),
        EndpointStatus::Connected => format!("Connected to {name}"),
        EndpointStatus::Failed(_) => format!("Not connected to {name}"),
    }
    .into()
}

/// Why the endpoint is not connected, if it is not.
fn reason(status: &EndpointStatus) -> Option<SharedString> {
    match status {
        EndpointStatus::Failed(reason) => Some(reason.clone()),
        EndpointStatus::Connecting | EndpointStatus::Connected => None,
    }
}
