use std::collections::HashMap;
use serde::{Deserialize, Serialize};
use base64::{Engine as _, engine::general_purpose};
use uuid::Uuid;
use tracing::{info, warn, error};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiKey {
    pub id: String,
    pub key: String,
    pub name: String,
    pub permissions: Vec<String>,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub last_used: Option<chrono::DateTime<chrono::Utc>>,
    pub expires_at: Option<chrono::DateTime<chrono::Utc>>,
    pub is_active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct User {
    pub id: String,
    pub username: String,
    pub password_hash: String,
    pub permissions: Vec<String>,
    pub api_keys: Vec<String>, // API key IDs
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub last_login: Option<chrono::DateTime<chrono::Utc>>,
    pub is_active: bool,
}

#[derive(Debug, Clone)]
pub struct AuthContext {
    pub user_id: Option<String>,
    pub api_key_id: Option<String>,
    pub permissions: Vec<String>,
    pub authenticated_at: chrono::DateTime<chrono::Utc>,
}

pub struct AuthManager {
    users: HashMap<String, User>,
    api_keys: HashMap<String, ApiKey>,
    sessions: HashMap<String, AuthContext>,
}

impl AuthManager {
    pub fn new() -> Self {
        Self {
            users: HashMap::new(),
            api_keys: HashMap::new(),
            sessions: HashMap::new(),
        }
    }

    pub fn create_user(&mut self, username: String, password: String, permissions: Vec<String>) -> Result<String, String> {
        if self.users.values().any(|u| u.username == username) {
            return Err("Username already exists".to_string());
        }

        let user_id = Uuid::new_v4().to_string();
        let password_hash = self.hash_password(&password)?;

        let user = User {
            id: user_id.clone(),
            username,
            password_hash,
            permissions,
            api_keys: vec![],
            created_at: chrono::Utc::now(),
            last_login: None,
            is_active: true,
        };

        self.users.insert(user_id.clone(), user);
        info!("Created user: {}", user_id);
        Ok(user_id)
    }

    pub fn authenticate_user(&mut self, username: &str, password: &str) -> Result<String, String> {
        let user = self.users.values_mut()
            .find(|u| u.username == username && u.is_active)
            .ok_or("Invalid credentials")?;

        if !self.verify_password(password, &user.password_hash)? {
            return Err("Invalid credentials".to_string());
        }

        user.last_login = Some(chrono::Utc::now());
        
        let session_id = Uuid::new_v4().to_string();
        let auth_context = AuthContext {
            user_id: Some(user.id.clone()),
            api_key_id: None,
            permissions: user.permissions.clone(),
            authenticated_at: chrono::Utc::now(),
        };

        self.sessions.insert(session_id.clone(), auth_context);
        info!("User authenticated: {}", username);
        Ok(session_id)
    }

    pub fn create_api_key(&mut self, user_id: &str, name: String, permissions: Vec<String>, expires_in_days: Option<u32>) -> Result<String, String> {
        let user = self.users.get_mut(user_id)
            .ok_or("User not found")?;

        let api_key_id = Uuid::new_v4().to_string();
        let api_key_secret = self.generate_api_key();
        
        let expires_at = expires_in_days.map(|days| {
            chrono::Utc::now() + chrono::Duration::days(days as i64)
        });

        let api_key = ApiKey {
            id: api_key_id.clone(),
            key: api_key_secret.clone(),
            name,
            permissions,
            created_at: chrono::Utc::now(),
            last_used: None,
            expires_at,
            is_active: true,
        };

        user.api_keys.push(api_key_id.clone());
        self.api_keys.insert(api_key_id.clone(), api_key);
        
        info!("Created API key for user: {}", user_id);
        Ok(api_key_secret)
    }

    pub fn authenticate_api_key(&mut self, api_key: &str) -> Result<AuthContext, String> {
        let key_data = self.api_keys.values_mut()
            .find(|k| k.key == api_key && k.is_active)
            .ok_or("Invalid API key")?;

        // Check expiration
        if let Some(expires_at) = key_data.expires_at {
            if chrono::Utc::now() > expires_at {
                key_data.is_active = false;
                return Err("API key expired".to_string());
            }
        }

        key_data.last_used = Some(chrono::Utc::now());

        Ok(AuthContext {
            user_id: None,
            api_key_id: Some(key_data.id.clone()),
            permissions: key_data.permissions.clone(),
            authenticated_at: chrono::Utc::now(),
        })
    }

    pub fn authenticate_basic_auth(&mut self, auth_header: &str) -> Result<AuthContext, String> {
        if !auth_header.starts_with("Basic ") {
            return Err("Invalid authorization header".to_string());
        }

        let encoded = &auth_header[6..];
        let decoded = general_purpose::STANDARD.decode(encoded)
            .map_err(|_| "Invalid base64 encoding")?;
        
        let credentials = String::from_utf8(decoded)
            .map_err(|_| "Invalid UTF-8 in credentials")?;

        let parts: Vec<&str> = credentials.splitn(2, ':').collect();
        if parts.len() != 2 {
            return Err("Invalid credentials format".to_string());
        }

        let username = parts[0];
        let password = parts[1];

        // Try API key authentication first
        if let Ok(auth_context) = self.authenticate_api_key(password) {
            return Ok(auth_context);
        }

        // Fall back to user authentication
        let session_id = self.authenticate_user(username, password)?;
        self.sessions.get(&session_id)
            .cloned()
            .ok_or("Session not found".to_string())
    }

    pub fn get_session(&self, session_id: &str) -> Option<&AuthContext> {
        self.sessions.get(session_id)
    }

    pub fn revoke_session(&mut self, session_id: &str) -> bool {
        self.sessions.remove(session_id).is_some()
    }

    pub fn revoke_api_key(&mut self, api_key_id: &str) -> Result<(), String> {
        let api_key = self.api_keys.get_mut(api_key_id)
            .ok_or("API key not found")?;

        api_key.is_active = false;
        info!("Revoked API key: {}", api_key_id);
        Ok(())
    }

    pub fn has_permission(&self, auth_context: &AuthContext, permission: &str) -> bool {
        auth_context.permissions.contains(&permission.to_string()) ||
        auth_context.permissions.contains(&"admin".to_string())
    }

    pub fn cleanup_expired_sessions(&mut self) {
        let now = chrono::Utc::now();
        let session_timeout = chrono::Duration::hours(24); // 24 hour session timeout

        self.sessions.retain(|_, context| {
            now.signed_duration_since(context.authenticated_at) < session_timeout
        });

        // Cleanup expired API keys
        for api_key in self.api_keys.values_mut() {
            if let Some(expires_at) = api_key.expires_at {
                if now > expires_at {
                    api_key.is_active = false;
                }
            }
        }
    }

    pub fn get_user_api_keys(&self, user_id: &str) -> Vec<&ApiKey> {
        if let Some(user) = self.users.get(user_id) {
            user.api_keys.iter()
                .filter_map(|key_id| self.api_keys.get(key_id))
                .collect()
        } else {
            vec![]
        }
    }

    pub fn update_user_permissions(&mut self, user_id: &str, permissions: Vec<String>) -> Result<(), String> {
        let user = self.users.get_mut(user_id)
            .ok_or("User not found")?;

        user.permissions = permissions;
        info!("Updated permissions for user: {}", user_id);
        Ok(())
    }

    pub fn deactivate_user(&mut self, user_id: &str) -> Result<(), String> {
        let user = self.users.get_mut(user_id)
            .ok_or("User not found")?;

        user.is_active = false;
        
        // Deactivate all user's API keys
        for api_key_id in &user.api_keys {
            if let Some(api_key) = self.api_keys.get_mut(api_key_id) {
                api_key.is_active = false;
            }
        }

        info!("Deactivated user: {}", user_id);
        Ok(())
    }

    fn hash_password(&self, password: &str) -> Result<String, String> {
        // In a real implementation, use a proper password hashing library like argon2
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};
        
        let mut hasher = DefaultHasher::new();
        password.hash(&mut hasher);
        Ok(format!("{:x}", hasher.finish()))
    }

    fn verify_password(&self, password: &str, hash: &str) -> Result<bool, String> {
        let computed_hash = self.hash_password(password)?;
        Ok(computed_hash == hash)
    }

    fn generate_api_key(&self) -> String {
        format!("zarza_{}", Uuid::new_v4().to_string().replace('-', ""))
    }
}

impl Default for AuthManager {
    fn default() -> Self {
        Self::new()
    }
}

// Middleware for warp
pub fn with_auth(
    auth_manager: std::sync::Arc<tokio::sync::RwLock<AuthManager>>,
) -> impl warp::Filter<Extract = (AuthContext,), Error = warp::Rejection> + Clone {
    warp::header::optional::<String>("authorization")
        .and(warp::any().map(move || auth_manager.clone()))
        .and_then(|auth_header: Option<String>, auth_manager: std::sync::Arc<tokio::sync::RwLock<AuthManager>>| async move {
            if let Some(auth_header) = auth_header {
                let mut auth_manager = auth_manager.write().await;
                match auth_manager.authenticate_basic_auth(&auth_header) {
                    Ok(auth_context) => Ok(auth_context),
                    Err(e) => {
                        warn!("Authentication failed: {}", e);
                        Err(warp::reject::custom(AuthError::Unauthorized))
                    }
                }
            } else {
                // Allow unauthenticated access for public endpoints
                Ok(AuthContext {
                    user_id: None,
                    api_key_id: None,
                    permissions: vec!["read".to_string()], // Basic read permissions
                    authenticated_at: chrono::Utc::now(),
                })
            }
        })
}

#[derive(Debug)]
pub struct AuthError {
    pub message: String,
}

impl AuthError {
    pub const UNAUTHORIZED: AuthError = AuthError {
        message: "Unauthorized".to_string(),
    };

    pub const FORBIDDEN: AuthError = AuthError {
        message: "Forbidden".to_string(),
    };
}

impl warp::reject::Reject for AuthError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_auth_manager_creation() {
        let auth_manager = AuthManager::new();
        assert_eq!(auth_manager.users.len(), 0);
        assert_eq!(auth_manager.api_keys.len(), 0);
    }

    #[test]
    fn test_create_user() {
        let mut auth_manager = AuthManager::new();
        let user_id = auth_manager.create_user(
            "testuser".to_string(),
            "password123".to_string(),
            vec!["read".to_string(), "write".to_string()],
        ).unwrap();

        assert!(!user_id.is_empty());
        assert_eq!(auth_manager.users.len(), 1);
        
        let user = auth_manager.users.get(&user_id).unwrap();
        assert_eq!(user.username, "testuser");
        assert!(user.is_active);
    }

    #[test]
    fn test_authenticate_user() {
        let mut auth_manager = AuthManager::new();
        let user_id = auth_manager.create_user(
            "testuser".to_string(),
            "password123".to_string(),
            vec!["read".to_string()],
        ).unwrap();

        let session_id = auth_manager.authenticate_user("testuser", "password123").unwrap();
        assert!(!session_id.is_empty());

        let auth_context = auth_manager.get_session(&session_id).unwrap();
        assert_eq!(auth_context.user_id, Some(user_id));
        assert!(auth_context.permissions.contains(&"read".to_string()));
    }

    #[test]
    fn test_create_api_key() {
        let mut auth_manager = AuthManager::new();
        let user_id = auth_manager.create_user(
            "testuser".to_string(),
            "password123".to_string(),
            vec!["read".to_string()],
        ).unwrap();

        let api_key = auth_manager.create_api_key(
            &user_id,
            "Test Key".to_string(),
            vec!["read".to_string()],
            Some(30),
        ).unwrap();

        assert!(api_key.starts_with("zarza_"));
        assert_eq!(auth_manager.api_keys.len(), 1);
    }

    #[test]
    fn test_authenticate_api_key() {
        let mut auth_manager = AuthManager::new();
        let user_id = auth_manager.create_user(
            "testuser".to_string(),
            "password123".to_string(),
            vec!["read".to_string()],
        ).unwrap();

        let api_key = auth_manager.create_api_key(
            &user_id,
            "Test Key".to_string(),
            vec!["read".to_string(), "write".to_string()],
            None,
        ).unwrap();

        let auth_context = auth_manager.authenticate_api_key(&api_key).unwrap();
        assert!(auth_context.api_key_id.is_some());
        assert!(auth_context.permissions.contains(&"read".to_string()));
        assert!(auth_context.permissions.contains(&"write".to_string()));
    }

    #[test]
    fn test_basic_auth() {
        let mut auth_manager = AuthManager::new();
        auth_manager.create_user(
            "testuser".to_string(),
            "password123".to_string(),
            vec!["read".to_string()],
        ).unwrap();

        let credentials = general_purpose::STANDARD.encode("testuser:password123");
        let auth_header = format!("Basic {}", credentials);

        let auth_context = auth_manager.authenticate_basic_auth(&auth_header).unwrap();
        assert!(auth_context.user_id.is_some());
        assert!(auth_context.permissions.contains(&"read".to_string()));
    }
}