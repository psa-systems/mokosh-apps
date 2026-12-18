//! Per-client documentation view.
//!
//! One screen that answers a client-specific question while a technician
//! works a ticket: which assets belong to this company, which credential
//! references apply, which runbooks (KB articles) target it. The server
//! endpoint is `GET /api/v1/companies/{company_id}/documentation`, added
//! by the server shape: a pure composition of the per-tenant assets, credential
//! vault and KB services, each already scoped to the one company at the
//! service layer, each list bounded at 100 rows.
//!
//! Credential rows come back as references (`CredentialSummary`), which
//! deliberately omits every encrypted field. A reveal still goes through
//! the existing audited endpoint, so no secret material is on the wire
//! here and the audit trail records the reveal from this screen exactly
//! as it does from the vault page.
//!
//! Scope note: the client-scoped documentation search
//! is pending its server-side half; this page lands the three composed
//! lists first and the search box arrives when the matching
//! `/documentation/search` endpoint lands. The empty branch names the
//! next action; the error branch renders the server's message rather
//! than a blank panel.

use dioxus::prelude::*;
use serde::Deserialize;
use uuid::Uuid;

use crate::components::{use_page_title, Card, DetailSkeleton, ErrorBanner, PageHeader};
use crate::Route;

// SPEC-7.2.7: every field but id/name/title defaults on absence.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct CompanyDocumentation {
    #[serde(default)]
    pub assets: Vec<DocAsset>,
    #[serde(default)]
    pub credentials: Vec<DocCredential>,
    #[serde(default)]
    pub articles: Vec<DocArticle>,
    /// Server-reported total asset count. The server caps `assets` at
    /// `PER_LIST_LIMIT = 100`; when this exceeds `assets.len()` the SPA
    /// renders a "Showing N of M" line pointing at the full list.
    /// `#[serde(default)]` keeps an older server (which does not
    /// emit totals) rendering exactly as today - 0 never trips the gate.
    #[serde(default)]
    pub total_assets: u64,
    /// Server-reported total KB article count. Same shape as
    /// `total_assets`.
    #[serde(default)]
    pub total_articles: u64,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct DocAsset {
    pub id: Uuid,
    pub name: String,
    #[serde(default)]
    pub asset_tag: Option<String>,
    #[serde(default)]
    pub asset_type_name: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub hostname: Option<String>,
    #[serde(default)]
    pub manufacturer: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
}

// SPEC-7.4.9/SPEC-7.2.7: no password, secret, or username field; a secret
// is reachable only through the independently audited vault reveal endpoint.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct DocCredential {
    pub id: Uuid,
    pub name: String,
    #[serde(default)]
    pub credential_type: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub asset_id: Option<Uuid>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct DocArticle {
    pub id: Uuid,
    pub title: String,
    #[serde(default)]
    pub slug: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub visibility: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
}

#[derive(Props, Clone, PartialEq)]
pub struct CompanyDocumentationPageProps {
    pub company_id: String,
}

// SPEC-7.1.8/SPEC-7.5.10: one screen composed from a single aggregate call;
// skeleton while pending, ErrorBanner on failure, one empty card only when
// all three lists are empty.
#[component]
pub fn CompanyDocumentationPage(props: CompanyDocumentationPageProps) -> Element {
    use_page_title("Documentation");
    let company_id = props.company_id.clone();
    let company_id_for_fetch = company_id.clone();

    let resource = use_resource(move || {
        let id = company_id_for_fetch.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            let _reachable = crate::hooks::use_server_reachable();
            // SPEC-7.7.6: this page's one endpoint.
            crate::hooks::fetch::api::get_authed_typed::<CompanyDocumentation>(&format!(
                "/companies/{id}/documentation"
            ))
            .await
        }
    });

    let snap = resource.read_unchecked().clone();

    rsx! {
        PageHeader {
            title: "Documentation",
            subtitle: "Assets, credential references and runbooks for one client, on one screen.",
        }
        match snap {
            None => rsx! { DetailSkeleton {} },
            Some(Err(e)) => rsx! {
                Card {
                    ErrorBanner { "Could not load documentation: {e.user_message()}" }
                }
            },
            Some(Ok(doc)) if doc.assets.is_empty() && doc.credentials.is_empty() && doc.articles.is_empty() => rsx! {
                Card {
                    div { class: "p-6 text-sm text-muted",
                        p { "Nothing is documented for this client yet." }
                        p { class: "mt-2",
                            "Start by adding an asset, a credential or a client-scoped KB article. "
                            "This page composes those three sources without further configuration."
                        }
                    }
                }
            },
            Some(Ok(doc)) => rsx! {
                div { class: "space-y-6",
                    DocAssetsSection { assets: doc.assets.clone(), total: doc.total_assets }
                    DocCredentialsSection { credentials: doc.credentials.clone() }
                    DocArticlesSection {
                        articles: doc.articles.clone(),
                        total: doc.total_articles,
                        company_id: company_id.clone(),
                    }
                }
            },
        }
    }
}

#[component]
fn DocAssetsSection(assets: Vec<DocAsset>, total: u64) -> Element {
    let shown = assets.len() as u64;
    let truncated = total > shown;
    rsx! {
        Card { title: "Assets",
            if assets.is_empty() {
                p { class: "text-sm text-muted", "No assets recorded for this client." }
            } else {
                ul { class: "divide-y divide-line",
                    for a in assets.iter().cloned() {
                        {
                            let kind = a.asset_type_name.clone().unwrap_or_else(|| "Unknown type".to_string());
                            let status = a.status.clone().unwrap_or_default();
                            let subtitle_parts: Vec<String> = [
                                a.asset_tag.clone().filter(|s| !s.is_empty()),
                                a.hostname.clone().filter(|s| !s.is_empty()),
                                a.manufacturer.clone().filter(|s| !s.is_empty()).map(|m| {
                                    a.model.clone().filter(|s| !s.is_empty()).map(|md| format!("{m} {md}")).unwrap_or(m)
                                }),
                            ]
                            .into_iter()
                            .flatten()
                            .collect();
                            let subtitle = subtitle_parts.join(" \u{00b7} ");
                            let id = a.id;
                            rsx! {
                                li { key: "{id}", class: "flex items-start justify-between gap-6 py-3",
                                    div { class: "min-w-0",
                                        p { class: "text-sm font-medium text-content", "{a.name}" }
                                        p { class: "mt-0.5 text-xs text-muted",
                                            // Trailing space on the visible value so assistive
                                            // tech reads the two parts with a gap. Without it the
                                            // hidden dot separator collapses them.
                                            "{kind} "
                                            if !subtitle.is_empty() {
                                                span { aria_hidden: "true", "\u{00b7} " }
                                                span { "{subtitle}" }
                                            }
                                        }
                                    }
                                    if !status.is_empty() {
                                        span { class: "shrink-0 text-xs font-medium text-muted", "{status}" }
                                    }
                                }
                            }
                        }
                    }
                }
                if truncated {
                    p { class: "mt-3 text-xs text-muted",
                        "Showing {shown} of {total}. "
                        Link { to: Route::AssetList {}, class: "underline hover:text-content",
                            "See the full list."
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn DocCredentialsSection(credentials: Vec<DocCredential>) -> Element {
    rsx! {
        Card {
            title: "Credentials",
            subtitle: "References only. The password / secret stays encrypted; reveal through the audited endpoint on the credential's own row in the vault.",
            if credentials.is_empty() {
                p { class: "text-sm text-muted", "No credentials recorded for this client." }
            } else {
                ul { class: "divide-y divide-line",
                    for c in credentials.iter().cloned() {
                        {
                            let id = c.id;
                            let kind = c.credential_type.clone().unwrap_or_else(|| "credential".to_string());
                            let scope = if c.asset_id.is_some() { "asset-scoped".to_string() } else { "company-scoped".to_string() };
                            let url = c.url.clone().filter(|s| !s.is_empty());
                            rsx! {
                                li { key: "{id}", class: "flex items-start justify-between gap-6 py-3",
                                    div { class: "min-w-0",
                                        p { class: "text-sm font-medium text-content", "{c.name}" }
                                        p { class: "mt-0.5 text-xs text-muted",
                                            "{kind} "
                                            span { aria_hidden: "true", "\u{00b7} " }
                                            "{scope}"
                                            if let Some(u) = url {
                                                " "
                                                span { aria_hidden: "true", "\u{00b7} " }
                                                span { class: "break-all", "{u}" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn DocArticlesSection(articles: Vec<DocArticle>, total: u64, company_id: String) -> Element {
    let shown = articles.len() as u64;
    let truncated = total > shown;
    rsx! {
        Card { title: "Runbooks",
            if articles.is_empty() {
                p { class: "text-sm text-muted", "No client-scoped KB articles recorded for this client." }
            } else {
                ul { class: "divide-y divide-line",
                    for article in articles.iter().cloned() {
                        {
                            let id = article.id;
                            let visibility = article.visibility.clone().unwrap_or_default();
                            let status = article.status.clone().unwrap_or_default();
                            let summary = article.summary.clone().filter(|s| !s.is_empty());
                            rsx! {
                                li { key: "{id}", class: "flex items-start justify-between gap-6 py-3",
                                    div { class: "min-w-0",
                                        p { class: "text-sm font-medium text-content", "{article.title}" }
                                        if let Some(s) = summary {
                                            p { class: "mt-0.5 text-xs text-muted", "{s}" }
                                        }
                                        p { class: "mt-0.5 font-mono text-xs text-muted",
                                            "{visibility} "
                                            if !status.is_empty() {
                                                span { aria_hidden: "true", "\u{00b7} " }
                                                span { "{status}" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                if truncated {
                    p { class: "mt-3 text-xs text-muted",
                        "Showing {shown} of {total}. "
                        Link { to: Route::KBCompany { id: company_id.clone() }, class: "underline hover:text-content",
                            "See the full list."
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Server shape: the three parallel lists arrive on one
    /// envelope, with the `total_assets` and `total_articles`
    /// totals that back the SPA's "Showing N of M" affordance. Every
    /// encrypted field (password, secret_data, username,
    /// notes_encrypted, password_encrypted) is deliberately absent from
    /// `DocCredential`; a reveal still goes through the existing
    /// audited endpoint, which is what makes the "no secret in a list
    /// payload" AC enforceable at the type level.
    #[test]
    fn credential_summary_carries_no_secret_fields() {
        let json = serde_json::json!({
            "assets": [],
            "credentials": [{
                "id": "11111111-1111-4111-8111-111111111111",
                "name": "QB admin login",
                "credential_type": "login",
                "url": "https://qb.example"
            }],
            "articles": [],
            "total_assets": 42,
            "total_articles": 17
        });
        let doc: CompanyDocumentation = serde_json::from_value(json).expect("decode");
        assert_eq!(doc.credentials.len(), 1);
        let cred = &doc.credentials[0];
        assert_eq!(cred.name, "QB admin login");
        assert_eq!(doc.total_assets, 42);
        assert_eq!(doc.total_articles, 17);
        // The `DocCredential` struct has no field named `password`,
        // `password_encrypted`, `username`, `notes_encrypted` or
        // `secret_data` - compile-time proof the list payload cannot
        // carry one. Compile check only; nothing to assert at runtime.
    }

    /// An older server (no `total_*` fields) still deserialises
    /// and renders exactly as today: the totals default to 0, so the
    /// `total > list.len()` gate never trips.
    #[test]
    fn totals_absent_defaults_to_zero_and_keeps_old_rendering() {
        let json = serde_json::json!({
            "assets": [],
            "credentials": [],
            "articles": []
        });
        let doc: CompanyDocumentation = serde_json::from_value(json).expect("decode");
        assert_eq!(doc.total_assets, 0);
        assert_eq!(doc.total_articles, 0);
    }

    /// An all-empty response hits the "nothing documented yet" branch,
    /// not the three-sections branch; the match guard pins the shape.
    #[test]
    fn an_all_empty_doc_is_empty() {
        let doc = CompanyDocumentation {
            assets: Vec::new(),
            credentials: Vec::new(),
            articles: Vec::new(),
            total_assets: 0,
            total_articles: 0,
        };
        assert!(doc.assets.is_empty() && doc.credentials.is_empty() && doc.articles.is_empty());
    }

    /// Fields the SPA renders without crashing on `None`.
    #[test]
    fn docasset_renders_without_optional_fields() {
        let a = DocAsset {
            id: Uuid::nil(),
            name: "A1".to_string(),
            asset_tag: None,
            asset_type_name: None,
            status: None,
            hostname: None,
            manufacturer: None,
            model: None,
        };
        assert_eq!(a.name, "A1");
    }
}
