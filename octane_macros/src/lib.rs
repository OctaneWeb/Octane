extern crate proc_macro;

mod route;
mod status;
mod util;

use proc_macro::TokenStream;

/// Used to generate status codes with their number
/// counter parts. You don't need to use this directly
/// as status codes are already declared for you.
#[proc_macro]
pub fn status_codes(toks: TokenStream) -> TokenStream {
    status::status_codes(toks)
}

/// Turn an `async fn` into a route, see `octane::macros::route`
#[proc_macro_attribute]
pub fn route(attr: TokenStream, item: TokenStream) -> TokenStream {
    route::route(attr, item)
}
