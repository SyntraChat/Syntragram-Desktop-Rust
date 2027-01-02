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
    EmailAddress,
    EmailCode,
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
            "authorizationStateWaitEmailAddress" => Self::EmailAddress,
            "authorizationStateWaitEmailCode" => Self::EmailCode,
            "authorizationStateWaitCode" => Self::Code,
            "authorizationStateWaitPassword" => Self::Password,
            "authorizationStateReady" => Self::Ready,
            "authorizationStateLoggingOut" | "authorizationStateClosing" => Self::Closing,
            "authorizationStateClosed" => Self::Closed,
            name if name.starts_with("authorizationState") => Self::Unsupported,
            _ => return None,
        })
    }

    pub fn is_email(self) -> bool {
        matches!(self, Self::EmailAddress | Self::EmailCode)
    }

    pub fn credential(self, input: &str) -> Option<Value> {
        let input = match self {
            Self::Phone | Self::Code | Self::EmailAddress | Self::EmailCode => input.trim(),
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
            Self::EmailAddress if valid_email(input) => {
                Some(json!({"@type":"setAuthenticationEmailAddress","email_address":input}))
            }
            Self::EmailCode
                if input.len() <= 64 && input.bytes().all(|byte| byte.is_ascii_alphanumeric()) =>
            {
                Some(json!({"@type":"checkAuthenticationEmailCode",
                    "code":{"@type":"emailAddressAuthenticationCode","code":input}}))
            }
            Self::Code => Some(json!({"@type":"checkAuthenticationCode","code":input})),
            Self::Password => Some(json!({"@type":"checkAuthenticationPassword","password":input})),
            _ => None,
        }
    }
}

fn valid_email(input: &str) -> bool {
    input.len() <= 254
        && !input
            .chars()
            .any(|character| character.is_control() || character.is_whitespace())
        && input.split_once('@').is_some_and(|(user, domain)| {
            !user.is_empty() && !domain.is_empty() && !domain.contains('@')
        })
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
    #[test]
    fn email_authorization_is_typed_and_trims_only_text_credentials() {
        assert_eq!(
            Auth::from_update(&json!({"@type":"authorizationStateWaitEmailAddress",
                "allow_apple_id":true,"allow_google_id":true})),
            Some(Auth::EmailAddress)
        );
        assert_eq!(
            Auth::from_update(&json!({"@type":"authorizationStateWaitEmailCode"})),
            Some(Auth::EmailCode)
        );
        assert_eq!(
            Auth::EmailAddress.credential(" synthetic@example.invalid "),
            Some(
                json!({"@type":"setAuthenticationEmailAddress","email_address":"synthetic@example.invalid"})
            )
        );
        assert_eq!(
            Auth::EmailCode.credential(" 001204 "),
            Some(
                json!({"@type":"checkAuthenticationEmailCode","code":{"@type":"emailAddressAuthenticationCode","code":"001204"}})
            )
        );
        for invalid in [
            "a@@example.invalid",
            "no-address",
            "a b@example.invalid",
            "a@",
        ] {
            assert!(Auth::EmailAddress.credential(invalid).is_none());
        }
        assert!(Auth::EmailCode.credential("external token").is_none());
        assert!(Auth::EmailCode.credential(&"1".repeat(65)).is_none());
    }
}
