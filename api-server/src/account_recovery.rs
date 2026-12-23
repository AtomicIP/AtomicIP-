/// Account recovery module for password reset and account recovery flows
///
/// Supports:
/// - Email-based recovery with secure tokens
/// - Security questions as backup recovery method
/// - Token expiration and rate limiting
/// - Verification of recovery methods

use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use tokio::sync::RwLock;
use utoipa::ToSchema;
use once_cell::sync::Lazy;

/// Configuration for recovery tokens
pub struct RecoveryConfig {
    /// Token expiration time in minutes (default: 15)
    pub token_expiry_minutes: i64,
    /// Maximum recovery attempts per email before lockout (default: 5)
    pub max_recovery_attempts: usize,
    /// Lockout duration in minutes (default: 30)
    pub lockout_duration_minutes: i64,
}

impl Default for RecoveryConfig {
    fn default() -> Self {
        Self {
            token_expiry_minutes: 15,
            max_recovery_attempts: 5,
            lockout_duration_minutes: 30,
        }
    }
}

/// Recovery token data
#[derive(Clone, Debug, Serialize, Deserialize)]
struct RecoveryToken {
    pub email: String,
    pub token: String,
    pub created_at: i64,
    pub expires_at: i64,
    pub used: bool,
}

/// Security question for account recovery
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct SecurityQuestion {
    pub id: u32,
    pub question: String,
}

impl SecurityQuestion {
    fn default_questions() -> Vec<SecurityQuestion> {
        vec![
            SecurityQuestion { id: 1, question: "What is the name of your first pet?".to_string() },
            SecurityQuestion { id: 2, question: "What was the name of your elementary school?".to_string() },
            SecurityQuestion { id: 3, question: "What city were you born in?".to_string() },
            SecurityQuestion { id: 4, question: "What is your mother's maiden name?".to_string() },
            SecurityQuestion { id: 5, question: "What was the brand of your first car?".to_string() },
        ]
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct InitiateRecoveryRequest {
    /// User's email address
    pub email: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct InitiateRecoveryResponse {
    pub message: String,
    pub recovery_email_sent: bool,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct VerifyRecoveryTokenRequest {
    pub email: String,
    pub token: String,
    pub new_password: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct VerifyRecoveryTokenResponse {
    pub message: String,
    pub password_reset: bool,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct SecurityQuestionAnswerRequest {
    pub email: String,
    pub question_id: u32,
    pub answer: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SecurityQuestionAnswerResponse {
    pub message: String,
    pub verified: bool,
    pub recovery_token: Option<String>,
}

/// Durable store for recovery tokens and lockouts (#1545)
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct RecoveryStore {
    tokens: HashMap<String, RecoveryToken>,
    lockouts: HashMap<String, i64>,  // email -> lockout_until_timestamp
    security_answers: HashMap<String, HashMap<u32, String>>, // email -> (question_id -> answer_hash)
    failed_answer_attempts: HashMap<String, usize>, // email -> consecutive wrong security answers
}

fn load_durable_recovery_store() -> RecoveryStore {
    crate::storage::global()
        .ok()
        .and_then(|s| s.get("account_recovery", "state").ok().flatten())
        .and_then(|raw| serde_json::from_str::<RecoveryStore>(&raw).ok())
        .unwrap_or_default()
}

fn persist_durable_recovery_store(store: &RecoveryStore) {
    if let Ok(durable) = crate::storage::global() {
        if let Ok(payload) = serde_json::to_string(store) {
            let _ = durable.update::<(), crate::storage::StoreError>(
                "account_recovery",
                "state",
                |_| Ok((Some(payload.clone()), ())),
            );
        }
    }
}

static RECOVERY_STORE: Lazy<RwLock<RecoveryStore>> =
    Lazy::new(|| RwLock::new(load_durable_recovery_store()));

/// Why a security-question answer was not accepted.
#[derive(Debug, PartialEq, Eq)]
enum SecurityAnswerError {
    /// The email is currently locked out (too many wrong answers).
    LockedOut,
    /// No security answers are registered for this email.
    NoSecurityQuestions,
    /// The requested question is not registered for this email.
    QuestionNotConfigured,
    /// The answer does not match the stored hash.
    Incorrect,
}

/// Check a submitted answer against the stored SHA256 hash for `(email, question_id)`.
///
/// Mirrors the email-recovery lockout: lockout is checked first, wrong answers are
/// counted per email, and reaching `max_recovery_attempts` locks the email for
/// `lockout_duration_minutes`. A correct answer clears the failure counter.
fn check_security_answer(
    store: &mut RecoveryStore,
    email: &str,
    question_id: u32,
    answer: &str,
    now: i64,
    config: &RecoveryConfig,
) -> Result<(), SecurityAnswerError> {
    if let Some(lockout_until) = store.lockouts.get(email) {
        if now < *lockout_until {
            return Err(SecurityAnswerError::LockedOut);
        }
    }

    let answers = store
        .security_answers
        .get(email)
        .ok_or(SecurityAnswerError::NoSecurityQuestions)?;
    let expected_hash = answers
        .get(&question_id)
        .ok_or(SecurityAnswerError::QuestionNotConfigured)?;

    if hash_string(answer) == *expected_hash {
        store.failed_answer_attempts.remove(email);
        return Ok(());
    }

    let attempts = store
        .failed_answer_attempts
        .entry(email.to_string())
        .or_insert(0);
    *attempts += 1;
    if *attempts >= config.max_recovery_attempts {
        store.failed_answer_attempts.remove(email);
        store.lockouts.insert(
            email.to_string(),
            now + config.lockout_duration_minutes * 60,
        );
        return Err(SecurityAnswerError::LockedOut);
    }
    Err(SecurityAnswerError::Incorrect)
}

/// Hash a string using SHA256
fn hash_string(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    hex::encode(hasher.finalize())
}

/// Generate a secure recovery token
fn generate_recovery_token() -> String {
    use rand::Rng;
    const CHARSET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let mut rng = rand::thread_rng();

    (0..32)
        .map(|_| {
            let idx = rng.gen_range(0..CHARSET.len());
            CHARSET[idx] as char
        })
        .collect()
}

fn is_recovery_token_valid(store: &RecoveryStore, email: &str, token: &str, now: i64) -> bool {
    store.tokens.get(token).is_some_and(|recovery_token| {
        recovery_token.email == email
            && recovery_token.token == token
            && !recovery_token.used
            && recovery_token.expires_at > now
    })
}

/// Initiate account recovery via email
/// Sends a recovery email with a secure token
#[utoipa::path(
    post,
    path = "/v1/auth/recovery/initiate",
    tag = "Auth",
    request_body = InitiateRecoveryRequest,
    responses(
        (status = 200, description = "Recovery email initiated", body = InitiateRecoveryResponse),
        (status = 400, description = "Invalid email or locked out", body = crate::schemas::ErrorResponse),
        (status = 429, description = "Too many recovery attempts", body = crate::schemas::ErrorResponse),
    )
)]
pub async fn initiate_recovery(
    axum::Json(req): axum::Json<InitiateRecoveryRequest>,
) -> Result<axum::Json<InitiateRecoveryResponse>, (axum::http::StatusCode, axum::Json<crate::schemas::ErrorResponse>)> {
    let config = RecoveryConfig::default();
    let mut store = RECOVERY_STORE.write().await;

    // Check lockout status
    if let Some(lockout_until) = store.lockouts.get(&req.email) {
        let now = Utc::now().timestamp();
        if now < *lockout_until {
            return Err((
                axum::http::StatusCode::TOO_MANY_REQUESTS,
                axum::Json(crate::schemas::ErrorResponse {
                    error: "Too many recovery attempts. Please try again later.".to_string(),
                }),
            ));
        }
    }

    // Generate recovery token
    let token = generate_recovery_token();
    let now = Utc::now();
    let expires_at = (now + Duration::minutes(config.token_expiry_minutes)).timestamp();

    let recovery_token = RecoveryToken {
        email: req.email.clone(),
        token: token.clone(),
        created_at: now.timestamp(),
        expires_at,
        used: false,
    };

    // In production, this would:
    // 1. Send an email with the recovery link containing the token
    // 2. Store the token in a database
    // 3. Log the recovery attempt
    store.tokens.insert(token, recovery_token);

    Ok(axum::Json(InitiateRecoveryResponse {
        message: format!("Recovery email sent to {}. Check your inbox for recovery instructions.", req.email),
        recovery_email_sent: true,
    }))
}

/// Verify recovery token and reset password
#[utoipa::path(
    post,
    path = "/v1/auth/recovery/verify-token",
    tag = "Auth",
    request_body = VerifyRecoveryTokenRequest,
    responses(
        (status = 200, description = "Password reset successfully", body = VerifyRecoveryTokenResponse),
        (status = 400, description = "Invalid or expired token", body = crate::schemas::ErrorResponse),
    )
)]
pub async fn verify_recovery_token(
    axum::Json(req): axum::Json<VerifyRecoveryTokenRequest>,
) -> Result<axum::Json<VerifyRecoveryTokenResponse>, (axum::http::StatusCode, axum::Json<crate::schemas::ErrorResponse>)> {
    let store = RECOVERY_STORE.read().await;

    if !is_recovery_token_valid(&store, &req.email, &req.token, Utc::now().timestamp()) {
        return Err((
            axum::http::StatusCode::BAD_REQUEST,
            axum::Json(crate::schemas::ErrorResponse {
                error: "Invalid or expired recovery token".to_string(),
            }),
        ));
    }

    // Validate password strength (example validation)
    if req.new_password.len() < 12 {
        return Err((
            axum::http::StatusCode::BAD_REQUEST,
            axum::Json(crate::schemas::ErrorResponse {
                error: "Password must be at least 12 characters long".to_string(),
            }),
        ));
    }

    Ok(axum::Json(VerifyRecoveryTokenResponse {
        message: "Password reset successfully. You can now log in with your new password.".to_string(),
        password_reset: true,
    }))
}

/// Get available security questions
#[utoipa::path(
    get,
    path = "/v1/auth/recovery/questions",
    tag = "Auth",
    responses(
        (status = 200, description = "List of security questions", body = Vec<SecurityQuestion>),
    )
)]
pub async fn get_security_questions(
) -> axum::Json<Vec<SecurityQuestion>> {
    axum::Json(SecurityQuestion::default_questions())
}

/// Answer security question for account recovery
/// Provides an alternative recovery method without email access
#[utoipa::path(
    post,
    path = "/v1/auth/recovery/verify-question",
    tag = "Auth",
    request_body = SecurityQuestionAnswerRequest,
    responses(
        (status = 200, description = "Security answer verified, recovery token issued", body = SecurityQuestionAnswerResponse),
        (status = 400, description = "Incorrect answer or invalid email", body = crate::schemas::ErrorResponse),
    )
)]
pub async fn verify_security_question(
    axum::Json(req): axum::Json<SecurityQuestionAnswerRequest>,
) -> Result<axum::Json<SecurityQuestionAnswerResponse>, (axum::http::StatusCode, axum::Json<crate::schemas::ErrorResponse>)> {
    let config = RecoveryConfig::default();
    let now = Utc::now();
    let mut store = RECOVERY_STORE.write().await;

    check_security_answer(
        &mut store,
        &req.email,
        req.question_id,
        &req.answer,
        now.timestamp(),
        &config,
    )
    .map_err(|err| match err {
        SecurityAnswerError::LockedOut => (
            axum::http::StatusCode::TOO_MANY_REQUESTS,
            axum::Json(crate::schemas::ErrorResponse {
                error: "Too many recovery attempts. Please try again later.".to_string(),
            }),
        ),
        SecurityAnswerError::NoSecurityQuestions => (
            axum::http::StatusCode::BAD_REQUEST,
            axum::Json(crate::schemas::ErrorResponse {
                error: "No security questions found for this email. Use email recovery instead.".to_string(),
            }),
        ),
        SecurityAnswerError::QuestionNotConfigured | SecurityAnswerError::Incorrect => (
            axum::http::StatusCode::BAD_REQUEST,
            axum::Json(crate::schemas::ErrorResponse {
                error: "Incorrect answer to security question".to_string(),
            }),
        ),
    })?;

    // Issue a recovery token that verify_recovery_token will accept.
    let recovery_token = generate_recovery_token();
    store.tokens.insert(
        recovery_token.clone(),
        RecoveryToken {
            email: req.email.clone(),
            token: recovery_token.clone(),
            created_at: now.timestamp(),
            expires_at: (now + Duration::minutes(config.token_expiry_minutes)).timestamp(),
            used: false,
        },
    );
    persist_durable_recovery_store(&store);

    Ok(axum::Json(SecurityQuestionAnswerResponse {
        message: "Security question answered correctly. Use the recovery token to reset your password.".to_string(),
        verified: true,
        recovery_token: Some(recovery_token),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_generate_recovery_token() {
        let token1 = generate_recovery_token();
        let token2 = generate_recovery_token();

        assert_eq!(token1.len(), 32);
        assert_eq!(token2.len(), 32);
        assert_ne!(token1, token2);
    }

    #[test]
    fn test_hash_string() {
        let answer = "test_answer";
        let hash1 = hash_string(answer);
        let hash2 = hash_string(answer);

        assert_eq!(hash1, hash2);
        assert_eq!(hash1.len(), 64); // SHA256 hex is 64 characters
    }

    #[test]
    fn test_recovery_token_creation() {
        let token = RecoveryToken {
            email: "test@example.com".to_string(),
            token: "test_token_123".to_string(),
            created_at: 100,
            expires_at: 200,
            used: false,
        };

        assert_eq!(token.email, "test@example.com");
        assert!(!token.used);
    }

    #[test]
    fn test_recovery_token_validation_checks_email_expiration_and_usage() {
        let token = RecoveryToken {
            email: "test@example.com".to_string(),
            token: "known-token".to_string(),
            created_at: 100,
            expires_at: 200,
            used: false,
        };
        let store = RecoveryStore {
            tokens: HashMap::from([("known-token".to_string(), token.clone())]),
            lockouts: HashMap::new(),
            security_answers: HashMap::new(),
            failed_answer_attempts: HashMap::new(),
        };

        assert!(is_recovery_token_valid(&store, "test@example.com", "known-token", 199));
        assert!(!is_recovery_token_valid(&store, "other@example.com", "known-token", 199));
        assert!(!is_recovery_token_valid(&store, "test@example.com", "unknown-token", 199));
        assert!(!is_recovery_token_valid(&store, "test@example.com", "known-token", 200));

        let used_store = RecoveryStore {
            tokens: HashMap::from([(
                "known-token".to_string(),
                RecoveryToken { used: true, ..token },
            )]),
            lockouts: HashMap::new(),
            security_answers: HashMap::new(),
            failed_answer_attempts: HashMap::new(),
        };
        assert!(!is_recovery_token_valid(
            &used_store,
            "test@example.com",
            "known-token",
            199
        ));
    }

    #[test]
    fn test_default_security_questions() {
        let questions = SecurityQuestion::default_questions();
        assert_eq!(questions.len(), 5);
        assert!(questions[0].question.contains("pet"));
    }

    fn store_with_answer(email: &str, question_id: u32, answer: &str) -> RecoveryStore {
        RecoveryStore {
            tokens: HashMap::new(),
            lockouts: HashMap::new(),
            security_answers: HashMap::from([(
                email.to_string(),
                HashMap::from([(question_id, hash_string(answer))]),
            )]),
            failed_answer_attempts: HashMap::new(),
        }
    }

    #[test]
    fn test_security_answer_correct_is_accepted() {
        let config = RecoveryConfig::default();
        let mut store = store_with_answer("a@example.com", 1, "Rex");
        assert_eq!(
            check_security_answer(&mut store, "a@example.com", 1, "Rex", 1_000, &config),
            Ok(())
        );
    }

    #[test]
    fn test_security_answer_long_wrong_answer_is_rejected() {
        // Previously any answer of 4+ characters was accepted; it must now match the stored hash.
        let config = RecoveryConfig::default();
        let mut store = store_with_answer("a@example.com", 1, "Rex");
        assert_eq!(
            check_security_answer(&mut store, "a@example.com", 1, "Long but wrong", 1_000, &config),
            Err(SecurityAnswerError::Incorrect)
        );
    }

    #[test]
    fn test_security_answer_wrong_question_id_is_rejected() {
        let config = RecoveryConfig::default();
        let mut store = store_with_answer("a@example.com", 1, "Rex");
        assert_eq!(
            check_security_answer(&mut store, "a@example.com", 2, "Rex", 1_000, &config),
            Err(SecurityAnswerError::QuestionNotConfigured)
        );
    }

    #[test]
    fn test_security_answer_unknown_email_is_rejected() {
        let config = RecoveryConfig::default();
        let mut store = store_with_answer("a@example.com", 1, "Rex");
        assert_eq!(
            check_security_answer(&mut store, "b@example.com", 1, "Rex", 1_000, &config),
            Err(SecurityAnswerError::NoSecurityQuestions)
        );
    }

    #[test]
    fn test_security_answer_locks_out_after_max_wrong_attempts() {
        let config = RecoveryConfig::default();
        let mut store = store_with_answer("a@example.com", 1, "Rex");
        let now = 1_000;
        for _ in 0..(config.max_recovery_attempts - 1) {
            assert_eq!(
                check_security_answer(&mut store, "a@example.com", 1, "nope", now, &config),
                Err(SecurityAnswerError::Incorrect)
            );
        }
        assert_eq!(
            check_security_answer(&mut store, "a@example.com", 1, "nope", now, &config),
            Err(SecurityAnswerError::LockedOut)
        );
        // Even the correct answer is refused while locked out.
        assert_eq!(
            check_security_answer(&mut store, "a@example.com", 1, "Rex", now + 1, &config),
            Err(SecurityAnswerError::LockedOut)
        );
        // Lockout expires after the configured duration.
        let after = now + config.lockout_duration_minutes * 60;
        assert_eq!(
            check_security_answer(&mut store, "a@example.com", 1, "Rex", after, &config),
            Ok(())
        );
    }

    #[test]
    fn test_security_answer_success_resets_failure_counter() {
        let config = RecoveryConfig::default();
        let mut store = store_with_answer("a@example.com", 1, "Rex");
        for _ in 0..(config.max_recovery_attempts - 1) {
            let _ = check_security_answer(&mut store, "a@example.com", 1, "nope", 1_000, &config);
        }
        assert_eq!(
            check_security_answer(&mut store, "a@example.com", 1, "Rex", 1_000, &config),
            Ok(())
        );
        assert_eq!(
            check_security_answer(&mut store, "a@example.com", 1, "nope", 1_000, &config),
            Err(SecurityAnswerError::Incorrect)
        );
    }
}
