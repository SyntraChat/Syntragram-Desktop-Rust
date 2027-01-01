use serde_json::{Value, json};

pub const VERSION: &str = "1.8.72";
pub const COMMIT: &str = "54c71aa51458b0e4ab6cab2fda1fb61a35ccf607";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Auth {
    #[default]
    Starting,
    Parameters,
    Phone,
    Qr,
    Code,
    Password,
    Ready,
    Closing,
    Closed,
    Unsupported,
}

impl Auth {
    pub fn from_update(update: &Value) -> Option<Self> {
        Some(match update.get("@type")?.as_str()? {
            "authorizationStateWaitTdlibParameters" => Self::Parameters,
            "authorizationStateWaitPhoneNumber" => Self::Phone,
            "authorizationStateWaitOtherDeviceConfirmation" => Self::Qr,
            "authorizationStateWaitCode" => Self::Code,
            "authorizationStateWaitPassword" => Self::Password,
            "authorizationStateReady" => Self::Ready,
            "authorizationStateLoggingOut" | "authorizationStateClosing" => Self::Closing,
            "authorizationStateClosed" => Self::Closed,
            name if name.starts_with("authorizationState") => Self::Unsupported,
            _ => return None,
        })
    }

    pub fn credential(self, input: &str) -> Option<Value> {
        let input = match self {
            Self::Phone | Self::Code => input.trim(),
            _ => input,
        };
        if input.is_empty() || input.len() > 1024 || input.contains('\0') {
            return None;
        }
        match self {
            Self::Phone
                if input.starts_with('+')
                    && input.len() > 1
                    && input[1..].bytes().all(|byte| byte.is_ascii_digit()) =>
            {
                Some(json!({"@type":"setAuthenticationPhoneNumber","phone_number":input}))
            }
            Self::Code => Some(json!({"@type":"checkAuthenticationCode","code":input})),
            Self::Password => Some(json!({"@type":"checkAuthenticationPassword","password":input})),
            _ => None,
        }
    }
}

pub fn request(mut body: Value, id: u64) -> Value {
    body["@extra"] = json!(id);
    body
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auth_and_correlation_follow_the_pinned_schema() {
        let update = json!({"@type":"authorizationStateWaitPassword"});
        assert_eq!(Auth::from_update(&update), Some(Auth::Password));
        let body = Auth::Password.credential(" synthetic ").unwrap();
        assert_eq!(
            request(body, 19),
            json!({"@type":"checkAuthenticationPassword","password":" synthetic ","@extra":19})
        );
        assert!(Auth::Ready.credential("dummy").is_none());
        assert_eq!(
            Auth::from_update(&json!({"@type":"authorizationStateWaitOtherDeviceConfirmation"})),
            Some(Auth::Qr)
        );
        assert!(Auth::Qr.credential("+1234").is_none());
        assert!(Auth::Phone.credential("dummy").is_none());
        assert_eq!(
            Auth::from_update(&json!({"@type":"authorizationStateWaitRegistration"})),
            Some(Auth::Unsupported)
        );
        assert!(
            Auth::Unsupported
                .credential("Fixture registration name")
                .is_none()
        );
    }
}
