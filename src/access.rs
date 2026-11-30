use crate::model::valid_dns;
use axum::{
    extract::{Request, State},
    http::{HeaderMap, Method, StatusCode, header, uri::Authority},
    middleware::Next,
    response::Response,
};

fn authority(value: &str) -> Option<Authority> {
    let addr: Authority = value.parse().ok()?;
    let host = addr.host();
    let ipv6 = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .and_then(|s| s.parse::<std::net::Ipv6Addr>().ok());
    if !valid_dns(host) && ipv6.is_none() {
        return None;
    }
    // Reject userinfo and malformed port suffixes that Authority::host ignores.
    let suffix = value.strip_prefix(host)?;
    if !suffix.is_empty() {
        let digits = suffix.strip_prefix(':')?;
        if !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        digits.parse::<u16>().ok()?;
    }
    Some(addr)
}

fn local(addr: &Authority) -> bool {
    let host = addr.host();
    host.eq_ignore_ascii_case("localhost") || matches!(host, "127.0.0.1" | "[::1]")
}

pub fn subscription_host(value: &str) -> Result<Authority, String> {
    authority(value)
        .filter(|h| !local(h))
        .ok_or_else(|| "ZEFRA_SUBSCRIPTION_HOST 需要独立的订阅主机名或 IP，可包含端口".into())
}

fn single_header<'a>(headers: &'a HeaderMap, key: &str) -> Option<&'a str> {
    let mut values = headers.get_all(key).iter();
    let first = values.next()?.to_str().ok()?;
    values.next().is_none().then_some(first)
}

pub async fn enforce(
    State(subscription): State<Option<Authority>>,
    request: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    let headers = request.headers();
    let host = single_header(headers, "host")
        .and_then(authority)
        .ok_or(StatusCode::FORBIDDEN)?;
    if request
        .uri()
        .authority()
        .is_some_and(|target| target != &host)
    {
        return Err(StatusCode::FORBIDDEN);
    }
    if local(&host) {
        let forwarded = headers.keys().any(|key| {
            key == "forwarded" || key == "x-real-ip" || key.as_str().starts_with("x-forwarded-")
        });
        if forwarded
            || (request.method() == Method::POST
                && !single_header(headers, header::ORIGIN.as_str())
                    .is_some_and(|o| o.eq_ignore_ascii_case(&format!("http://{host}"))))
        {
            return Err(StatusCode::FORBIDDEN);
        }
    } else {
        let feed = matches!(
            request.uri().path(),
            "/subscriptions/mihomo" | "/subscriptions/sing-box" | "/subscriptions/shadowrocket"
        );
        if subscription.as_ref() != Some(&host)
            || !feed
            || !matches!(*request.method(), Method::GET | Method::HEAD)
        {
            return Err(StatusCode::FORBIDDEN);
        }
    }
    Ok(next.run(request).await)
}
