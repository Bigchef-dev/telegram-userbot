use std::fmt;

/// Chaîne secrète dont l'affichage de débogage est toujours masqué.
///
/// La valeur n'est accessible que par [`SecretString::expose`], à réserver aux appels
/// qui en ont réellement besoin (connexion Telegram, écriture du fichier de session).
#[derive(Clone, PartialEq, Eq)]
pub struct SecretString(String);

impl SecretString {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("SecretString([redacted])")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_never_leaks_the_value() {
        let secret = SecretString::new("token-value");
        assert_eq!(secret.expose(), "token-value");
        assert_eq!(format!("{secret:?}"), "SecretString([redacted])");
        assert!(!format!("{secret:?}").contains("token-value"));
    }
}
