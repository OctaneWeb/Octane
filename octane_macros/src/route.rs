//! The `#[route]` attribute. Parsed by hand, so that the crate keeps having
//! no dependencies.

use proc_macro::{Delimiter, Group, Ident, Span, TokenStream, TokenTree};

/// What went wrong and where to point the compiler error
struct Error(Span, String);

type Result<T> = std::result::Result<T, Error>;

fn error<T>(span: Span, message: impl Into<String>) -> Result<T> {
    Err(Error(span, message.into()))
}

pub fn route(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand(attr, item).unwrap_or_else(|Error(span, message)| {
        let code = format!("::std::compile_error!({:?});", message);
        spanned(&code, span)
    })
}

/// Turn `async fn name(req, res, var: &str, state: &State) -> Flow` into
/// `fn name(state: State) -> Endpoint`, with the original function inside
fn expand(attr: TokenStream, item: TokenStream) -> Result<TokenStream> {
    let (method, path, vars) = parse_attr(attr)?;
    let function = Function::parse(item)?;
    if function.params.len() < 2 {
        return error(
            function.name.span(),
            "a route takes the request and the response: \
             `req: &MatchedRequest<'_>, res: &mut Response<'_>`",
        );
    }

    // the request and response, then url variables by name, the rest is state
    let mut args = spanned("__octane_req, __octane_res,", Span::call_site());
    let mut state = TokenStream::new();
    for param in &function.params[2..] {
        let (name, ty) = named_param(param)?;
        // a variable `:type` is the parameter `r#type`
        let text = name.to_string();
        let var = text.trim_start_matches("r#");
        if vars.iter().any(|v| v == var) {
            args.extend(spanned(
                &format!("__octane_req.vars.get({:?}).unwrap_or_default(),", var),
                name.span(),
            ));
        } else {
            let ty = referenced(ty, &name)?;
            args.extend(spanned(&format!("&{},", name), name.span()));
            state.extend(vec![TokenTree::from(name)]);
            state.extend(spanned(":", Span::call_site()));
            state.extend(ty);
            state.extend(spanned(",", Span::call_site()));
        }
    }

    // the function as it was written, under another name so that state with
    // the function's name doesn't shadow it
    let handler_name = Ident::new("__octane_handler", function.name.span());
    let mut body = function.inner_attrs;
    body.extend(spanned("async fn", Span::call_site()));
    body.extend(vec![TokenTree::from(handler_name.clone())]);
    body.extend(function.signature_and_body);

    let mut closure = spanned("|__octane_req, __octane_res|", Span::call_site());
    closure.extend(vec![
        TokenTree::from(handler_name),
        group(Delimiter::Parenthesis, args),
    ]);
    closure.extend(spanned(".await", Span::call_site()));

    let mut endpoint = spanned(
        &format!(
            "::octane::request::RequestMethod::{}, {:?}, ::octane::route_async!",
            method, path
        ),
        Span::call_site(),
    );
    endpoint.extend(vec![group(Delimiter::Parenthesis, closure)]);
    body.extend(spanned(
        "::octane::router::Endpoint::new",
        Span::call_site(),
    ));
    body.extend(vec![group(Delimiter::Parenthesis, endpoint)]);

    let mut output = function.outer;
    output.extend(spanned("fn", Span::call_site()));
    output.extend(vec![
        TokenTree::from(function.name),
        group(Delimiter::Parenthesis, state),
    ]);
    output.extend(spanned("-> ::octane::router::Endpoint", Span::call_site()));
    output.extend(vec![group(Delimiter::Brace, body)]);
    Ok(output)
}

/// `GET, "/path"`, or only `"/path"` for every method. Returns the name of
/// the `RequestMethod` variant, the path and its url variables.
fn parse_attr(attr: TokenStream) -> Result<(&'static str, String, Vec<String>)> {
    const USAGE: &str = "expected `#[route(GET, \"/path\")]`, or `#[route(\"/path\")]` \
                         for every method";
    let toks: Vec<TokenTree> = attr.into_iter().collect();
    let (method, literal) = match toks.as_slice() {
        [TokenTree::Literal(path)] => ("All", path),
        [TokenTree::Ident(method), TokenTree::Punct(comma), TokenTree::Literal(path)]
            if comma.as_char() == ',' =>
        {
            let variant = match method.to_string().as_str() {
                "GET" => "Get",
                "HEAD" => "Head",
                "POST" => "Post",
                "PUT" => "Put",
                "DELETE" => "Delete",
                "PATCH" => "Patch",
                _ => {
                    return error(
                        method.span(),
                        "unknown method, expected GET, HEAD, POST, PUT, DELETE or PATCH",
                    )
                }
            };
            (variant, path)
        }
        _ => return error(toks.first().map_or(Span::call_site(), |t| t.span()), USAGE),
    };
    let repr = literal.to_string();
    let path = match repr.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        Some(path) => path,
        None => return error(literal.span(), USAGE),
    };
    match check_path(path) {
        Ok(vars) => Ok((method, path.to_owned(), vars)),
        Err(message) => error(literal.span(), format!("invalid route path: {}", message)),
    }
}

/// Refuse paths no request can match, or that don't mean what they look
/// like. Returns the names of the url variables.
fn check_path(path: &str) -> std::result::Result<Vec<String>, String> {
    if !path.starts_with('/') {
        return Err("it has to start with `/`".into());
    }
    for c in path.chars() {
        match c {
            '?' | '#' => {
                return Err(format!(
                    "`{}` isn't part of a path, query strings are in `req.query`",
                    c
                ))
            }
            '{' | '}' => return Err("url variables are written `:name`".into()),
            '\\' => return Err("`\\` isn't allowed".into()),
            c if c.is_control() => return Err("control characters aren't allowed".into()),
            _ => {}
        }
    }
    let encoded = path
        .as_bytes()
        .windows(3)
        .any(|w| w[0] == b'%' && w[1].is_ascii_hexdigit() && w[2].is_ascii_hexdigit());
    if encoded {
        return Err("requests are percent-decoded before they are matched, \
                    write the decoded character"
            .into());
    }
    let mut vars: Vec<String> = Vec::new();
    if path == "/" {
        return Ok(vars);
    }
    // one trailing slash is fine
    let segments = path[1..].strip_suffix('/').unwrap_or(&path[1..]);
    for segment in segments.split('/') {
        match segment {
            "" => return Err("it has an empty segment (`//`)".into()),
            "." | ".." => return Err("`.` and `..` segments aren't allowed".into()),
            _ => {}
        }
        if let Some(var) = segment.strip_prefix(':') {
            let mut chars = var.chars();
            let valid = chars
                .next()
                .map_or(false, |c| c.is_ascii_alphabetic() || c == '_')
                && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
            if !valid {
                return Err(format!("`:{}` isn't a valid variable name", var));
            }
            if vars.iter().any(|v| v == var) {
                return Err(format!("the variable `:{}` is there twice", var));
            }
            vars.push(var.to_owned());
        }
    }
    Ok(vars)
}

struct Function {
    // docs, cfgs and the visibility, they belong to the generated function
    outer: TokenStream,
    // every other attribute stays on the handler, `#[allow(..)]` for example
    inner_attrs: TokenStream,
    name: Ident,
    // the tokens of each parameter
    params: Vec<Vec<TokenTree>>,
    // everything after the name
    signature_and_body: TokenStream,
}

impl Function {
    fn parse(item: TokenStream) -> Result<Self> {
        const EXPECTED: &str = "`#[route]` goes on an `async fn` without generics";
        let mut outer = TokenStream::new();
        let mut inner_attrs = TokenStream::new();
        let mut toks = item.into_iter().peekable();
        while is_punct(toks.peek(), '#') {
            let attr: Vec<TokenTree> = toks.by_ref().take(2).collect();
            let name = match attr.get(1) {
                Some(TokenTree::Group(g)) => g.stream().into_iter().next(),
                _ => None,
            };
            let outside = ["doc", "cfg", "cfg_attr", "deprecated"];
            if name.map_or(false, |n| outside.contains(&n.to_string().as_str())) {
                outer.extend(attr);
            } else {
                inner_attrs.extend(attr);
            }
        }
        if is_ident(toks.peek(), "pub") {
            outer.extend(toks.next());
            if let Some(TokenTree::Group(_)) = toks.peek() {
                outer.extend(toks.next());
            }
        }
        for keyword in &["async", "fn"] {
            if !is_ident(toks.peek(), keyword) {
                let span = toks.peek().map_or(Span::call_site(), |t| t.span());
                return error(span, EXPECTED);
            }
            toks.next();
        }
        let name = match toks.next() {
            Some(TokenTree::Ident(name)) => name,
            _ => return error(Span::call_site(), EXPECTED),
        };
        let rest: Vec<TokenTree> = toks.collect();
        let params = match rest.first() {
            Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Parenthesis => {
                split_params(g.stream())
            }
            _ => return error(name.span(), EXPECTED),
        };
        if !is_punct(rest.get(1), '-') {
            return error(name.span(), "a route has to return a `Flow`");
        }
        Ok(Function {
            outer,
            inner_attrs,
            name,
            params,
            signature_and_body: rest.into_iter().collect(),
        })
    }
}

/// Split at the commas that aren't inside of `<..>`
fn split_params(params: TokenStream) -> Vec<Vec<TokenTree>> {
    let mut split = vec![Vec::new()];
    let mut depth = 0;
    let mut previous = ' ';
    for tok in params {
        let c = match &tok {
            TokenTree::Punct(p) => p.as_char(),
            _ => ' ',
        };
        match c {
            '<' => depth += 1,
            // not the arrow of `Fn() -> T`
            '>' if previous != '-' => depth -= 1,
            _ => {}
        }
        previous = c;
        if c == ',' && depth == 0 {
            split.push(Vec::new());
        } else {
            split.last_mut().unwrap().push(tok);
        }
    }
    split.retain(|param| !param.is_empty());
    split
}

/// The name and type of a `name: Type` parameter
fn named_param(param: &[TokenTree]) -> Result<(Ident, &[TokenTree])> {
    match param {
        [TokenTree::Ident(name), TokenTree::Punct(colon), ty @ ..]
            if colon.as_char() == ':' && name.to_string() != "_" =>
        {
            Ok((name.clone(), ty))
        }
        _ => error(param[0].span(), "expected a parameter like `name: &Type`"),
    }
}

/// The `T` of a `&T`
fn referenced(ty: &[TokenTree], name: &Ident) -> Result<TokenStream> {
    match ty {
        [TokenTree::Punct(and), rest @ ..]
            if and.as_char() == '&'
                && !is_ident(rest.first(), "mut")
                && !is_punct(rest.first(), '\'') =>
        {
            Ok(rest.iter().cloned().collect())
        }
        _ => error(
            name.span(),
            format!(
                "`{}` isn't a variable of the path, so it is state, \
                 which is taken by reference: `{0}: &Type`",
                name
            ),
        ),
    }
}

fn is_punct(tok: Option<&TokenTree>, c: char) -> bool {
    matches!(tok, Some(TokenTree::Punct(p)) if p.as_char() == c)
}

fn is_ident(tok: Option<&TokenTree>, name: &str) -> bool {
    matches!(tok, Some(TokenTree::Ident(i)) if i.to_string() == name)
}

fn group(delimiter: Delimiter, stream: TokenStream) -> TokenTree {
    Group::new(delimiter, stream).into()
}

/// Parse `code`, with errors in it reported at `span`
fn spanned(code: &str, span: Span) -> TokenStream {
    fn respan(stream: TokenStream, span: Span) -> TokenStream {
        stream
            .into_iter()
            .map(|tok| {
                let mut tok = match tok {
                    TokenTree::Group(g) => group(g.delimiter(), respan(g.stream(), span)),
                    tok => tok,
                };
                tok.set_span(span);
                tok
            })
            .collect()
    }
    respan(code.parse().unwrap(), span)
}
