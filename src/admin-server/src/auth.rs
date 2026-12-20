// Copyright 2023 RobustMQ Team
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use std::sync::Arc;

use axum::{
    extract::{ConnectInfo, Request, State},
    http::{HeaderMap, StatusCode},
    middleware::Next,
    response::{IntoResponse, Json, Response},
    routing::post,
    Router,
};
use common_config::config::BrokerConfig;
use jsonwebtoken::{decode, encode, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::state::HttpState;

pub const LOGIN_PATH: &str = "/api/v1/login";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Claims {
    pub sub: String,
    pub exp: u64,
    pub iat: u64,
}

/// Authenticated caller of the admin API, inserted into request extensions by
/// [`auth_middleware`].
#[derive(Debug, Clone)]
pub struct AdminPrincipal {
    pub username: String,
    /// Only the configured admin account holds the admin role.
    pub is_admin: bool,
}

impl AdminPrincipal {
    pub fn new(username: String, config: &BrokerConfig) -> Self {
        Self {
            is_admin: username == config.admin.username,
            username,
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Serialize)]
pub struct LoginResponse {
    pub token: String,
    pub expires_in: u64,
}

#[derive(Debug, Serialize)]
struct ApiResponse<T: Serialize> {
    code: i32,
    data: T,
    message: String,
}

fn ok<T: Serialize>(data: T) -> Json<ApiResponse<T>> {
    Json(ApiResponse {
        code: 0,
        data,
        message: "success".to_string(),
    })
}

pub fn auth_router() -> Router<Arc<HttpState>> {
    Router::new().route(LOGIN_PATH, post(login_handler))
}

pub async fn login_handler(
    State(state): State<Arc<HttpState>>,
    Json(req): Json<LoginRequest>,
) -> Response {
    let config = common_config::broker::broker_config();
    let admin = &config.admin;

    if req.username != admin.username || req.password != admin.password {
        return (
            StatusCode::UNAUTHORIZED,
            Json(ApiResponse {
                code: 401,
                data: (),
                message: "Invalid username or password".to_string(),
            }),
        )
            .into_response();
    }

    match generate_token(config) {
        Ok((token, expires_in)) => {
            let _ = state; // state available for future use
            ok(LoginResponse { token, expires_in }).into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ApiResponse {
                code: 500,
                data: (),
                message: format!("Failed to generate token: {e}"),
            }),
        )
            .into_response(),
    }
}

pub fn generate_token(config: &BrokerConfig) -> Result<(String, u64), jsonwebtoken::errors::Error> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let ttl_secs = config.admin.token_ttl_hours * 3600;
    let claims = Claims {
        sub: config.admin.username.clone(),
        iat: now,
        exp: now + ttl_secs,
    };
    let encoding_key = EncodingKey::from_secret(config.admin.jwt_secret.as_bytes())?;
    let token = encode(&Header::default(), &claims, &encoding_key)?;
    Ok((token, ttl_secs))
}

pub fn verify_token(
    token: &str,
    config: &BrokerConfig,
) -> Result<Claims, jsonwebtoken::errors::Error> {
    let decoding_key = DecodingKey::from_secret(config.admin.jwt_secret.as_bytes())?;
    let token_data = decode::<Claims>(token, &decoding_key, &Validation::default())?;
    Ok(token_data.claims)
}

/// Returns true if the request originates from loopback (127.0.0.1 / ::1).
fn is_loopback(addr: &SocketAddr) -> bool {
    addr.ip().is_loopback()
}

/// Auth middleware: loopback requests bypass token auth; others must carry a
/// valid Bearer token. On success the authenticated [`AdminPrincipal`] is
/// attached to the request extensions so handlers can perform explicit role
/// checks.
pub async fn auth_middleware(
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    State(state): State<Arc<HttpState>>,
    headers: HeaderMap,
    mut request: Request,
    next: Next,
) -> Response {
    let config = common_config::broker::broker_config();

    // Skip token auth for loopback (local CLI / curl usage), but still record
    // a principal so handlers have a consistent identity to authorize against.
    if is_loopback(&addr) {
        request
            .extensions_mut()
            .insert(AdminPrincipal::new(config.admin.username.clone(), config));
        return next.run(request).await;
    }

    let _ = state; // available for future token revocation list

    // Extract Bearer token
    let token = match extract_bearer(&headers) {
        Some(t) => t,
        None => {
            return (
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({
                    "code": 401,
                    "data": null,
                    "message": "Missing Authorization header"
                })),
            )
                .into_response()
        }
    };

    match verify_token(token, config) {
        Ok(claims) => {
            let principal = AdminPrincipal::new(claims.sub, config);
            if !principal.is_admin {
                return (
                    StatusCode::FORBIDDEN,
                    Json(serde_json::json!({
                        "code": 403,
                        "data": null,
                        "message": "Forbidden: admin role required"
                    })),
                )
                    .into_response();
            }
            request.extensions_mut().insert(principal);
            next.run(request).await
        }
        Err(_) => (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({
                "code": 401,
                "data": null,
                "message": "Invalid or expired token"
            })),
        )
            .into_response(),
    }
}

fn extract_bearer(headers: &HeaderMap) -> Option<&str> {
    headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admin_principal_only_accepts_configured_admin() {
        let config = BrokerConfig::default();
        let admin = AdminPrincipal::new(config.admin.username.clone(), &config);
        assert!(admin.is_admin);

        let other = AdminPrincipal::new("not-the-admin".to_string(), &config);
        assert!(!other.is_admin);
    }
}
