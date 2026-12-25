//! The interface. It knows nothing about windows or hosts: give it [`Input`] and a [`Feed`] each
//! frame, and it returns a picture and a list of [`Action`]s.
pub mod app;
pub mod canvas;
mod die;
mod pages;
mod portal;
mod secret;
pub mod ui;

pub use app::{App, Feed};
pub use ui::{Action, Input};
