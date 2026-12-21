#![allow(clippy::all)]
#![allow(clippy::type_complexity)]
#![forbid(unsafe_code)]
// wasm32-wasip3 has std, only tokio is missing there, so the router is
// available to the WASIp3 server too
#![cfg_attr(
    not(any(
        feature = "std",
        all(feature = "wasm", target_os = "wasi", target_env = "p3")
    )),
    no_std
)]
//! Octane is a web server that's modelled after express (a very
//! popular and easy to use web framework) for rust.
//!
//! While minimising dependencies, Octane thrives to be a high performance
//! web server while being easy to use at the same time.
//!
//! This is a documentation reference. It's best used if you know what you are looking for
//! If you don't then start with https://github.com/OctaneWeb/octane-examples Octane examples
//! github repository.
//!
//! # Example
//!
//! Get started by adding the lib entry in your cargo.toml file
//!
//! ```toml
//! octane = "0.3"
//! tokio = { version = "1.54.1", features = ["macros", "rt-multi-thread"] }
//! ```
//!
//! and then in your main.rs,
//!
//! ```no_run
//! # #[cfg(feature = "std")]
//! # mod example {
//! use octane::prelude::*;
//! use std::error::Error;
//!
//! #[tokio::main]
//! async fn main() -> Result<(), Box<dyn Error>> {
//!     let mut app = Octane::new();
//!     app.get("/",
//!         route_stop!(
//!             |req, res| {
//!                 res.send("Hello, World");
//!             }
//!         ),
//!     )?;
//!     let port = 8080;
//!     app.listen(port, || {
//!         println!("Server running on {}", port)
//!     }).await
//! }
//! # }
//! # fn main() {}
//! ```
//! and now you can see the page at [http://localhost:8080](http://localhost:8080).
//!
//! ## Features
//!
//! Octane divides most of the things that one might _leave_ out for
//! any reason into features. These include,
//!
//! - `faithful`: To make octane conform to http spec
//! with some added overhead
//! - `query_strings`: To enable query string parsing, eg. `?foo=bar&bar=foo`
//! - `cookies`: To enable basic cookie parsing and value handling.
//! - `url_variables`: To support variables in url.
//! - `raw_headers`: No longer has an effect, header names are always kept
//! as they were sent and matched without regard to case.
//! - `rustls`: To use rustls for ssl.
//! - `openSSL`: To use openssl for ssl.
//! - `io-uring`: On Linux, to read and write connections through io_uring
//! rather than epoll, see [io_uring](#io_uring).
//! - `std`: The tokio based server, everything except [`portable`]. All the
//! features above imply it.
//! - `default`: The default set includes std, faithful, query_strings, cookies,
//! url_variables, raw_headers.
//!
//! ## `no_std`
//!
//! With `default-features = false` the crate is `#![no_std]` and exposes only
//! [`portable`], the allocation-free HTTP/1.x core: a parser that borrows from
//! a caller-provided buffer, a response encoder and a serve loop that runs on
//! any transport implementing [`portable::server::Connection`]. That covers
//! WASI, bare-metal TCP stacks like smoltcp, or raw sockets without tokio.
//!
//! ```toml
//! octane = { version = "0.3", default-features = false }
//! ```
//!
//! On `wasm32-wasip3` the `wasm` feature adds `octane::wasip3`: octane's
//! router with async handlers, filled through the same
//! [`Route`](router/trait.Route.html) trait as the tokio server, and a
//! `serve` that creates the listening socket over `wasi:sockets` and serves
//! every connection as a concurrent task. tokio isn't used there; add
//! `url_variables` for routes like `/users/:id`:
//!
//! ```toml
//! octane = { version = "0.3", default-features = false, features = ["wasm", "url_variables"] }
//! ```
//!
//! ## io_uring
//!
//! On Linux, the `io-uring` feature serves connections, plain and TLS,
//! through tokio's io_uring `NetRing`: each read and write is an operation
//! submitted to the runtime's io_uring instance, and receives take their
//! buffer from a pool the server shares only once data arrives. It needs a
//! fork of tokio, patched in for every crate of the workspace, and tokio's
//! unstable APIs:
//!
//! ```toml
//! [dependencies]
//! octane = { version = "0.3", features = ["io-uring"] }
//!
//! [patch.crates-io]
//! tokio = { git = "https://github.com/Daksh14/tokio", branch = "daksh14/ring-net-data-structure" }
//! ```
//!
//! built with `RUSTFLAGS="--cfg tokio_unstable"`. Runtimes made by
//! `#[tokio::main]` or with `enable_all` have io_uring then. A runtime without
//! it, or a kernel older than 5.19, is served through epoll as usual. On other
//! systems the feature does nothing.
//!
//! **Note**: If both `rustls` and `openSSL` features are enabled then
//! octane will throw a `compile_error!`
//!
//! The rust code you would use to setup openssl will be same as rustls (not including certs and keys).
//! If you want to switch between any of them, its just the matter of editing your cargo.toml
//! to enable the feature.
#[cfg(feature = "std")]
/// Configurations for Octane web server
pub mod config;
#[cfg(feature = "std")]
pub(crate) mod connection;
#[cfg(any(
    feature = "std",
    all(feature = "wasm", target_os = "wasi", target_env = "p3")
))]
pub(crate) mod constants;
#[cfg(feature = "cookies")]
/// Module for cookie parsing and handling
pub mod cookie;
#[cfg(any(
    feature = "std",
    all(feature = "wasm", target_os = "wasi", target_env = "p3")
))]
pub(crate) mod decode;
#[cfg(feature = "std")]
pub(crate) mod error;
#[cfg(feature = "std")]
pub(crate) mod file_handler;
#[cfg(feature = "fuzzing")]
#[doc(hidden)]
pub mod fuzzing;
#[cfg(feature = "std")]
pub(crate) mod http;
#[cfg(any(
    feature = "std",
    all(feature = "wasm", target_os = "wasi", target_env = "p3")
))]
pub(crate) mod method;
#[cfg(any(
    feature = "std",
    all(feature = "wasm", target_os = "wasi", target_env = "p3")
))]
pub(crate) mod path;
#[cfg(feature = "std")]
/// Decoding query strings, form bodies and url components
pub mod query;
#[cfg(feature = "std")]
/// Request module contains the ongoing request and methods to read from it
pub mod request;
#[cfg(feature = "std")]
/// Responder module contains the response which will be sent
pub mod responder;
#[cfg(feature = "std")]
/// The router module has utilities to create routes and custom routers
pub mod router;
#[cfg(any(
    feature = "std",
    all(feature = "wasm", target_os = "wasi", target_env = "p3")
))]
pub(crate) mod routes;
#[cfg(feature = "std")]
pub(crate) mod server;
#[cfg(feature = "std")]
/// Server struct that manages request/response and allows the routes to enter in
pub use crate::server::Octane;
#[cfg(feature = "std")]
pub(crate) mod server_builder;
#[cfg(feature = "std")]
pub(crate) mod shutdown;
#[cfg(feature = "std")]
pub(crate) mod time;
#[cfg(feature = "std")]
pub(crate) mod tls;
#[cfg(all(feature = "io-uring", tokio_unstable, target_os = "linux"))]
pub(crate) mod uring;
#[cfg(feature = "std")]
pub(crate) mod util;

// re exports
#[cfg(feature = "extended_queries")]
pub use crate::query::QueryValue;
/// The allocation-free HTTP/1.x core, available with and without `std`.
/// See the [`no_std`](index.html#no_std) section.
pub use octane_http as portable;
/// Serving from a WASIp3 component with octane's router, see the
/// [`no_std`](index.html#no_std) section. Needs the `wasm` feature and the
/// `wasm32-wasip3` target.
#[cfg(all(feature = "wasm", target_os = "wasi", target_env = "p3"))]
pub mod wasip3;
/// The [`#[route]`](macros/attr.route.html) attribute. It isn't in the
/// [`prelude`], where the name is taken by the `route!` macro. With both
/// imported, `#[route]` and `route!` work next to each other on Rust 1.97 and
/// later. Older compilers only see the attribute, write `octane::route!` for
/// the macro there. The other macros aren't affected.
#[cfg(feature = "std")]
pub mod macros {
    /// Turn an `async fn` into a route.
    ///
    /// The attribute takes the method (`GET`, `HEAD`, `POST`, `PUT`,
    /// `DELETE` or `PATCH`, leave it out for every method) and the path,
    /// which is checked when compiling. The function takes:
    ///
    /// 1. the request and the response
    /// 2. any url variables of the path, as a `&str` parameter with the
    ///    variable's name. They are also in `req.vars`. Needs the
    ///    `url_variables` feature.
    /// 3. any state, like a database handle or an `Arc`, by reference
    ///
    /// Calling the function with the state it needs, by value, gives the
    /// route for [`Octane::register`](crate::Octane::register). The state is
    /// kept with the route and not cloned per request.
    ///
    /// ```
    /// # #[cfg(feature = "url_variables")]
    /// # mod example {
    /// use octane::macros::route;
    /// use octane::prelude::*;
    /// use std::collections::HashMap;
    /// use std::sync::Arc;
    ///
    /// type Users = HashMap<String, String>;
    ///
    /// #[route(GET, "/users/:id")]
    /// async fn user(
    ///     _req: &MatchedRequest<'_>,
    ///     res: &mut Response<'_>,
    ///     id: &str,
    ///     users: &Arc<Users>,
    /// ) -> Flow {
    ///     match users.get(id) {
    ///         Some(name) => res.send(name.clone()),
    ///         None => res.status(octane::StatusCode::NotFound).send("no such user"),
    ///     };
    ///     Flow::Stop
    /// }
    ///
    /// # pub fn main() {
    /// let users = Arc::new(Users::new());
    /// let mut app = Octane::new();
    /// app.register(user(Arc::clone(&users))).unwrap();
    /// # }
    /// # }
    /// # #[cfg(feature = "url_variables")]
    /// # example::main();
    /// ```
    ///
    /// Paths that could never match are refused:
    ///
    /// ```compile_fail
    /// use octane::macros::route;
    /// use octane::prelude::*;
    ///
    /// #[route(GET, "users//:id")]
    /// async fn user(_req: &MatchedRequest<'_>, _res: &mut Response<'_>) -> Flow {
    ///     Flow::Stop
    /// }
    /// ```
    pub use octane_macros::route;
}
pub use octane_http::StatusCode;
/// Prelude here brings in scope, the [`Route`](router/trait.Route.html) and
/// [`Config`](config/trait.Config.html) trait, [`Octane`](struct.Octane.html) main server
/// and [`Router`](router/struct.Router.html) struct with the [`Flow`](router/enum.Flow.html)
/// enum, the [`route`](macro.route.html), [`route_next`](macro.route_next.html),
/// [`route_stop`](macro.route_stop.html) macros and their async counterparts
/// [`route_async`](macro.route_async.html),
/// [`route_async_next`](macro.route_async_next.html) and
/// [`route_async_stop`](macro.route_async_stop.html). For the `#[route]`
/// attribute, see [`macros`](macros/index.html).
#[cfg(feature = "std")]
pub mod prelude {
    pub use crate::config::Config;
    pub use crate::request::MatchedRequest;
    pub use crate::responder::Response;
    pub use crate::Octane;
    pub use crate::{
        route, route_async, route_async_next, route_async_stop, route_next, route_stop,
        router::{Flow, Route, Router},
    };
}

#[cfg(all(feature = "openSSL", feature = "rustls"))]
compile_error!("openSSL and rustls are both enabled, you may want to remove one of them");

#[cfg(all(feature = "io-uring", target_os = "linux", not(tokio_unstable)))]
compile_error!(
    "the io-uring feature uses tokio's unstable io_uring API, build with RUSTFLAGS=\"--cfg tokio_unstable\""
);
