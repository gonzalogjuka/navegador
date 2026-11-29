//! Sitios de reuniones donde Astro prende el modo reunión solo, antes de que cargue la página (fase 7.2): entrar a la
//! reunión y dar permiso al micrófono alcanza. En otros sitios queda el botón del micrófono.

const HOSTS: &[&str] = &[
    "meet.google.com",
    "teams.microsoft.com",
    "teams.live.com",
    "teams.cloud.microsoft",
    "zoom.us",
    "zoom.com", // y subdominios: app.zoom.us, us02web.zoom.us, empresa.zoom.us…
    "whereby.com",
    "meet.jit.si",
];

/// Si el host es de un sitio de reuniones (o un subdominio suyo). Sin distinguir mayúsculas ni el punto final.
pub fn is_meeting(host: Option<&str>) -> bool {
    let Some(host) = host.filter(|h| !h.is_empty()) else { return false };
    let host = host.to_lowercase();
    let host = host.trim_end_matches('.');
    HOSTS.iter().any(|h| host == *h || host.strip_suffix(h).is_some_and(|rest| rest.ends_with('.')))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_meeting_sites_only() {
        let cases: &[(Option<&str>, bool)] = &[
            (Some("meet.google.com"), true),
            (Some("teams.microsoft.com"), true),
            (Some("teams.live.com"), true),
            (Some("app.zoom.us"), true),
            (Some("us02web.zoom.us"), true),
            (Some("whereby.com"), true),
            (Some("MEET.GOOGLE.COM."), true),
            (Some("google.com"), false),
            (Some("mail.google.com"), false),
            (Some("notzoom.us"), false),
            (Some("zoom.us.evil.com"), false),
            (None, false),
        ];
        for (host, meeting) in cases {
            assert_eq!(is_meeting(*host), *meeting, "{host:?}");
        }
    }
}
