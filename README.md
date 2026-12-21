<p align="center">
    <img src="https://avatars.githubusercontent.com/u/65298932" width="200">
</p>
<h1 align="center">Octane 🚀</h1>
<p float="left">
    <a href="https://github.com/OctaneWeb/Octane/blob/develop/LICENSE"  ><img src="https://img.shields.io/github/license/OctaneWeb/Octane"></a>
    <a href="https://github.com/OctaneWeb/Octane/actions" title="Rust worklow"><img src="https://img.shields.io/github/workflow/status/OctaneWeb/Octane/Rust"></a>
    <a href="https://github.com/OctaneWeb/Octane/issues" title="Issues"><img src="https://img.shields.io/github/issues/OctaneWeb/Octane"></a>
    <a href="https://crates.io/crates/octane" title="Crates.io"><img src="https://img.shields.io/crates/v/octane"></a>
    <a href="https://discord.gg/j6PsmNC" title="Discord server"><img src="https://img.shields.io/discord/708306551705698446"></a>
</p>

[Latest docs](https://docs.rs/octane/0.3.0/octane/)


A high-powered web server aimed at minimizing dependencies while maintaining speed. Modeled after Express, a popular Javascript web framework, Octane combines the speed of Rust with the ease-of-use and flexibility of Express to create the optimal user experience.

- Multithreaded 🚄
- Asynchronous design 🐆
- Easy to use, intuitive design 🌱
- TLS enabled, rustls/openssl ready 🔒
- io_uring on Linux with the `io-uring` feature, see the crate docs for setup ⚡
- Minimal dependencies (working to reduce them more!) 💕
- no_std wasip3 support using fixed stack sizes! 💕

#  Basic Usage 

Create an octane instance, and then you can register your methods on it using `app.METHOD()` without async handlers.

See async handlers in tests
https://github.com/OctaneWeb/Octane/blob/develop/tests/async_handlers.rs

```rust
use octane::prelude::*;
use std::error::Error;

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let mut app = Octane::new();
    app.ssl(8001)
        .key("templates/key.pem")
        .cert("templates/cert.pem"); // Setup ssl

    app.get(
        "/",
        route_async!(|req, res| {
            tokio::time::sleep(Duration::from_millis(5)).await;
            res.send("Hello, World");
            Flow::Stop
        }),
    );

    app.add(Octane::static_dir("templates"))?;
    app.listen(8000, || println!("Server Started!")).await
}
```

## Async functions with `#[route]`

`#[route(METHOD, "/path")]` turns an `async fn` into a route, leave the method out to answer all of them. The path is checked
when compiling. After the request and the response, the function takes:

- url variables, as a `&str` parameter with the name used in the path
- shared state, like a database handle or an `Arc`, by reference

Call the function with its state and `register` the result.

```rust
use octane::macros::route; // not in the prelude, `route!` has the same name there
use octane::prelude::*;
use std::error::Error;
use std::sync::Arc;

struct Db; // your database handle

impl Db {
    async fn user_name(&self, id: &str) -> String {
        format!("user {}", id)
    }
}

#[route(GET, "/users/:id")]
async fn user(_req: &MatchedRequest<'_>, res: &mut Response<'_>, id: &str, db: &Arc<Db>) -> Flow {
    res.send(db.user_name(id).await);
    Flow::Stop
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let db = Arc::new(Db);
    let mut app = Octane::new();

    app.register(user(Arc::clone(&db)))?;

    // the same state in a closure: list it in brackets, it's cloned for you
    app.get(
        "/first",
        route_async!([db], |req, res| {
            res.send(db.user_name("1").await);
            Flow::Stop
        }),
    )?;

    app.listen(8000, || println!("Server Started!")).await
}
```

On compilers before Rust 1.97, importing `#[route]` hides the synchronous `route!` macro in that module, write `octane::route!` there.

# Road to production [beta stage]

The initial version of this web server was written by hand, both the parser and router 5 years ago during 2020. Since then there's various fuzzing implementations and tests to test the integrity of 
the server. The web server also had audits from OpenAI's daybreak models and Claude's capability scanning. Since the web server uses minimal dependencies, the attack vector is also reduced. 

This web server is supposed to be a deterministic set of codes that people can use in production. A web server doesn't need huge dependencies, large binary sizes or build times. When developing for WASM targets, the binary
size matters even if you are running the guest program on a server using `wasmtime`

Templating frameworks like topcoat should be supported on top of Octane, since Octane is an OS agnostic http implementation.

# Docs

Documentation will be available on [docs.rs](https://docs.rs/octane/).

# Roadmap to production
- [ ] QUIC
- [ ] h2
- [ ] h3
- [ ] basic compression support
- [x] ALPN, SSL, RustTLS support
- [x] Efficient error handling (using enums instead of `Box<dyn Error>`)
- [ ] io-uring multishot and zero copy send / receive (tokio)
- [x] Tracing
- [ ] Dial9
- [ ] Topcoat/Dixous support

- Much more....

# Contribute

Checkout [CONTRIBUTING.md](https://github.com/OctaneWeb/Octane/blob/develop/CONTRIBUTING.md) for info on how to contribute to this project

# License

OctaneWeb/Octane is licensed under the
[MIT License.](https://github.com/OctaneWeb/Octane/blob/master/LICENSE) 
