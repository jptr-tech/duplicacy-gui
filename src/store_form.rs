//! Reusable "add / edit store" form, including the import prompt for stores
//! that already contain backups.

use crate::config::{Store, slug_storage_name};
use crate::fl;
use crate::secrets::StoreSecrets;
use crate::views::error_box;
use cosmic::Element;
use cosmic::iced::Length;
use cosmic::widget;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    Local,
    Sftp,
    S3,
    S3Compat,
    Wasabi,
    B2,
    Storj,
    WebDav,
    Samba,
    Dropbox,
    GDrive,
    OneDrive,
    Custom,
}

#[derive(Clone, Copy)]
pub struct CredField {
    pub key: &'static str,
    pub label: &'static str,
    pub placeholder: &'static str,
    pub secret: bool,
}

const SFTP_FIELDS: [CredField; 3] = [
    CredField {
        key: "ssh_password",
        label: "SSH password",
        placeholder: "Leave empty if using a key file",
        secret: true,
    },
    CredField {
        key: "ssh_key_file",
        label: "Private key file",
        placeholder: "/home/you/.ssh/id_ed25519",
        secret: false,
    },
    CredField {
        key: "ssh_passphrase",
        label: "Key passphrase",
        placeholder: "Optional",
        secret: true,
    },
];
const S3_FIELDS: [CredField; 2] = [
    CredField {
        key: "s3_id",
        label: "Access key ID",
        placeholder: "Access key ID",
        secret: false,
    },
    CredField {
        key: "s3_secret",
        label: "Secret access key",
        placeholder: "Secret access key",
        secret: true,
    },
];
const WASABI_FIELDS: [CredField; 2] = [
    CredField {
        key: "wasabi_key",
        label: "Access key",
        placeholder: "Wasabi access key",
        secret: false,
    },
    CredField {
        key: "wasabi_secret",
        label: "Secret key",
        placeholder: "Wasabi secret key",
        secret: true,
    },
];
const B2_FIELDS: [CredField; 2] = [
    CredField {
        key: "b2_id",
        label: "Key ID or account ID",
        placeholder: "Application key ID or account ID",
        secret: false,
    },
    CredField {
        key: "b2_key",
        label: "Application key",
        placeholder: "Application key",
        secret: true,
    },
];
const STORJ_FIELDS: [CredField; 2] = [
    CredField {
        key: "storj_key",
        label: "API access key",
        placeholder: "Storj API access key",
        secret: true,
    },
    CredField {
        key: "storj_passphrase",
        label: "Passphrase",
        placeholder: "Storj passphrase",
        secret: true,
    },
];
const WEBDAV_FIELDS: [CredField; 1] = [CredField {
    key: "webdav_password",
    label: "WebDAV password",
    placeholder: "WebDAV password",
    secret: true,
}];
const SAMBA_FIELDS: [CredField; 1] = [CredField {
    key: "smb_password",
    label: "Samba password",
    placeholder: "Samba password",
    secret: true,
}];
const DROPBOX_FIELDS: [CredField; 1] = [CredField {
    key: "dropbox_token",
    label: "Refresh token",
    placeholder: "Dropbox refresh token",
    secret: true,
}];
const GCD_FIELDS: [CredField; 1] = [CredField {
    key: "gcd_token",
    label: "Token file",
    placeholder: "/path/to/gcd_token.json",
    secret: false,
}];
const ONE_FIELDS: [CredField; 1] = [CredField {
    key: "one_token",
    label: "Token file",
    placeholder: "/path/to/one_token.json",
    secret: false,
}];

impl Provider {
    pub const ALL: [Provider; 13] = [
        Provider::Local,
        Provider::Sftp,
        Provider::S3,
        Provider::S3Compat,
        Provider::Wasabi,
        Provider::B2,
        Provider::Storj,
        Provider::WebDav,
        Provider::Samba,
        Provider::Dropbox,
        Provider::GDrive,
        Provider::OneDrive,
        Provider::Custom,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Provider::Local => "local",
            Provider::Sftp => "sftp",
            Provider::S3 => "s3",
            Provider::S3Compat => "s3compat",
            Provider::Wasabi => "wasabi",
            Provider::B2 => "b2",
            Provider::Storj => "storj",
            Provider::WebDav => "webdav",
            Provider::Samba => "samba",
            Provider::Dropbox => "dropbox",
            Provider::GDrive => "gdrive",
            Provider::OneDrive => "onedrive",
            Provider::Custom => "custom",
        }
    }

    pub fn from_id(id: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|provider| provider.id() == id)
            .unwrap_or(Provider::Custom)
    }

    pub fn label(self) -> &'static str {
        match self {
            Provider::Local => "Local disk or mounted drive",
            Provider::Sftp => "SFTP server",
            Provider::S3 => "Amazon S3",
            Provider::S3Compat => "S3-compatible (MinIO, etc.)",
            Provider::Wasabi => "Wasabi",
            Provider::B2 => "Backblaze B2",
            Provider::Storj => "Storj",
            Provider::WebDav => "WebDAV",
            Provider::Samba => "Samba / SMB share",
            Provider::Dropbox => "Dropbox",
            Provider::GDrive => "Google Drive",
            Provider::OneDrive => "Microsoft OneDrive",
            Provider::Custom => "Custom URL",
        }
    }

    pub fn url_hint(self) -> &'static str {
        match self {
            Provider::Local => "A folder on this computer or a mounted drive.",
            Provider::Sftp => "sftp://user@host/path (use // for an absolute path)",
            Provider::S3 => "s3://region@amazon.com/bucket/path",
            Provider::S3Compat => "s3c://region@host/bucket/path or minios://region@host/bucket",
            Provider::Wasabi => "wasabi://region@s3.wasabisys.com/bucket/path",
            Provider::B2 => "b2://bucket-name",
            Provider::Storj => "storj://satellite/bucket/path",
            Provider::WebDav => "webdav://user@host/path (or webdavs:// for HTTPS)",
            Provider::Samba => "smb://user@host/share/path",
            Provider::Dropbox => "dropbox://path/to/storage",
            Provider::GDrive => "gcd://path/to/storage",
            Provider::OneDrive => "one://path/to/storage (or odb:// for business)",
            Provider::Custom => "Any storage URL supported by Duplicacy.",
        }
    }

    pub fn url_placeholder(self) -> &'static str {
        match self {
            Provider::Local => "/path/to/storage",
            Provider::Sftp => "sftp://user@host/path/to/storage",
            Provider::S3 => "s3://us-east-1@amazon.com/bucket/path",
            Provider::S3Compat => "minios://region@host/bucket/path",
            Provider::Wasabi => "wasabi://us-east-1@s3.wasabisys.com/bucket/path",
            Provider::B2 => "b2://bucket-name",
            Provider::Storj => "storj://us1.storj.io:7777/bucket",
            Provider::WebDav => "webdav://user@host/path/to/storage",
            Provider::Samba => "smb://user@host/share/path",
            Provider::Dropbox => "dropbox://path/to/storage",
            Provider::GDrive => "gcd://path/to/storage",
            Provider::OneDrive => "one://path/to/storage",
            Provider::Custom => "s3://region@amazon.com/bucket/path",
        }
    }

    pub fn cred_fields(self) -> &'static [CredField] {
        match self {
            Provider::Local | Provider::Custom => &[],
            Provider::Sftp => &SFTP_FIELDS,
            Provider::S3 | Provider::S3Compat => &S3_FIELDS,
            Provider::Wasabi => &WASABI_FIELDS,
            Provider::B2 => &B2_FIELDS,
            Provider::Storj => &STORJ_FIELDS,
            Provider::WebDav => &WEBDAV_FIELDS,
            Provider::Samba => &SAMBA_FIELDS,
            Provider::Dropbox => &DROPBOX_FIELDS,
            Provider::GDrive => &GCD_FIELDS,
            Provider::OneDrive => &ONE_FIELDS,
        }
    }

    /// Fields shown in the simple form. Everything else lives under Advanced.
    pub fn essential_keys(self) -> &'static [&'static str] {
        match self {
            Provider::Local | Provider::Sftp | Provider::Custom => &[],
            Provider::S3 | Provider::S3Compat => &["s3_id", "s3_secret"],
            Provider::Wasabi => &["wasabi_key", "wasabi_secret"],
            Provider::B2 => &["b2_id", "b2_key"],
            Provider::Storj => &["storj_key", "storj_passphrase"],
            Provider::WebDav => &["webdav_password"],
            Provider::Samba => &["smb_password"],
            Provider::Dropbox => &["dropbox_token"],
            Provider::GDrive => &["gcd_token"],
            Provider::OneDrive => &["one_token"],
        }
    }
}

#[derive(Clone, Debug)]
pub struct StoreCandidate {
    pub store: Store,
    pub creds: StoreSecrets,
}

#[derive(Clone, Debug)]
pub enum StoreFormStep {
    Details,
    Import {
        candidate: StoreCandidate,
        snapshot_ids: Vec<String>,
        selected: Vec<String>,
        destinations: BTreeMap<String, String>,
    },
}

#[derive(Clone, Debug)]
pub struct StoreForm {
    pub editing_id: Option<String>,
    pub provider: Provider,
    pub name: String,
    pub storage_name: String,
    pub storage_name_touched: bool,
    pub url: String,
    pub cred_values: BTreeMap<String, String>,
    pub encrypted: bool,
    pub password: String,
    pub password_confirm: String,
    pub error: Option<String>,
    pub verifying: bool,
    pub allow_save_anyway: bool,
    pub show_advanced: bool,
    pub step: StoreFormStep,
}

impl Default for StoreForm {
    fn default() -> Self {
        Self {
            editing_id: None,
            provider: Provider::Local,
            name: String::new(),
            storage_name: "default".to_string(),
            storage_name_touched: false,
            url: String::new(),
            cred_values: BTreeMap::new(),
            encrypted: false,
            password: String::new(),
            password_confirm: String::new(),
            error: None,
            verifying: false,
            allow_save_anyway: false,
            show_advanced: false,
            step: StoreFormStep::Details,
        }
    }
}

impl StoreForm {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn for_edit(store: &Store) -> Self {
        Self {
            editing_id: Some(store.id.clone()),
            provider: Provider::from_id(&store.provider),
            name: store.name.clone(),
            storage_name: store.storage_name.clone(),
            storage_name_touched: true,
            url: store.url.clone(),
            cred_values: BTreeMap::new(),
            encrypted: store.encrypted,
            password: String::new(),
            password_confirm: String::new(),
            error: None,
            verifying: false,
            allow_save_anyway: false,
            show_advanced: false,
            step: StoreFormStep::Details,
        }
    }

    pub fn is_editing(&self) -> bool {
        self.editing_id.is_some()
    }

    pub fn validate(
        &self,
        existing_stores: &[Store],
        existing_secrets: &StoreSecrets,
    ) -> Result<StoreCandidate, String> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err("Give this store a friendly name.".into());
        }
        let url = self.url.trim();
        if url.is_empty() {
            return Err("Enter the storage URL or path.".into());
        }
        let editing_id = self.editing_id.as_deref();
        let storage_name = if let Some(original) = existing_stores
            .iter()
            .find(|store| Some(store.id.as_str()) == editing_id)
        {
            original.storage_name.clone()
        } else {
            slug_storage_name(if self.storage_name.trim().is_empty() {
                name
            } else {
                self.storage_name.trim()
            })
        };
        if existing_stores.iter().any(|other| {
            Some(other.id.as_str()) != editing_id
                && other.storage_name.eq_ignore_ascii_case(&storage_name)
        }) {
            return Err(format!(
                "Another store already uses the storage name `{storage_name}`. Choose a different name."
            ));
        }

        let editing = self.editing_id.is_some();
        let existing_encrypted = editing && existing_secrets.contains_key("password");
        let mut creds = StoreSecrets::new();
        for field in self.provider.cred_fields() {
            if let Some(value) = self.cred_values.get(field.key) {
                let value = if field.secret {
                    value.clone()
                } else {
                    value.trim().to_string()
                };
                if !value.is_empty() {
                    creds.insert(field.key.to_string(), value);
                }
            }
        }
        if self.encrypted {
            if editing {
                if !self.password.is_empty() || !self.password_confirm.is_empty() {
                    if self.password.len() < 8 {
                        return Err("Duplicacy needs encryption passwords to be at least 8 characters.".into());
                    }
                    if self.password != self.password_confirm {
                        return Err("The two passwords do not match.".into());
                    }
                    creds.insert("password".into(), self.password.clone());
                } else if existing_encrypted {
                    // Preserve the saved password when the field is left blank.
                    if let Some(saved) = existing_secrets.get("password") {
                        creds.insert("password".into(), saved.clone());
                    }
                } else {
                    return Err("Enter the store's encryption password.".into());
                }
            } else {
                if self.password.len() < 8 {
                    return Err("Duplicacy needs encryption passwords to be at least 8 characters.".into());
                }
                if self.password != self.password_confirm {
                    return Err("The two passwords do not match.".into());
                }
                creds.insert("password".into(), self.password.clone());
            }
        }

        if editing {
            // Preserve credential fields that were left blank while editing.
            for (key, value) in existing_secrets {
                if key == "password" && (!self.encrypted || !self.password.is_empty() || !existing_encrypted) {
                    continue;
                }
                if !creds.contains_key(key) {
                    creds.insert(key.clone(), value.clone());
                }
            }
        }

        let id = self
            .editing_id
            .clone()
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let credential_keys = creds.keys().cloned().collect();
        Ok(StoreCandidate {
            store: Store {
                id,
                name: name.to_string(),
                storage_name,
                url: url.to_string(),
                encrypted: self.encrypted,
                provider: self.provider.id().to_string(),
                credential_keys,
            },
            creds,
        })
    }

    pub fn enter_import(
        &mut self,
        candidate: StoreCandidate,
        snapshot_ids: Vec<String>,
    ) {
        let home = dirs::home_dir().unwrap_or_default();
        let home_entries = std::fs::read_to_string(home.join(".duplicacy").join("preferences"))
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .and_then(|value| value.as_array().cloned())
            .unwrap_or_default();
        let mut destinations = BTreeMap::new();
        for id in &snapshot_ids {
            let home_matches = !home.as_os_str().is_empty()
                && home_entries.iter().any(|entry| {
                    let id_matches = entry["id"].as_str() == Some(id.as_str());
                    let name_matches =
                        entry["name"].as_str() == Some(candidate.store.storage_name.as_str());
                    let url_matches = entry["storage"].as_str() == Some(candidate.store.url.as_str());
                    id_matches && (name_matches || url_matches)
                });
            let destination = if home_matches {
                home.clone()
            } else {
                home.join("Duplicacy").join(safe_folder_name(id))
            };
            destinations.insert(id.clone(), destination.display().to_string());
        }
        self.step = StoreFormStep::Import {
            candidate,
            selected: snapshot_ids.clone(),
            snapshot_ids,
            destinations,
        };
        self.error = None;
        self.allow_save_anyway = false;
    }

    pub fn set_import_destination(&mut self, snapshot_id: &str, path: String) {
        if let StoreFormStep::Import { destinations, .. } = &mut self.step {
            destinations.insert(snapshot_id.to_string(), path);
        }
    }

    pub fn toggle_import(&mut self, snapshot_id: &str) {
        if let StoreFormStep::Import { selected, .. } = &mut self.step {
            if let Some(pos) = selected.iter().position(|id| id == snapshot_id) {
                selected.remove(pos);
            } else {
                selected.push(snapshot_id.to_string());
            }
        }
    }

    /// Returns the selected imports (snapshot id, destination) or an error if a
    /// selected destination is empty.
    pub fn selected_imports(&self) -> Result<(StoreCandidate, Vec<(String, String)>), String> {
        let StoreFormStep::Import {
            candidate,
            selected,
            destinations,
            snapshot_ids,
        } = &self.step
        else {
            return Err("Not importing".into());
        };
        let mut imports = Vec::new();
        for id in snapshot_ids {
            if !selected.contains(id) {
                continue;
            }
            let destination = destinations.get(id).map(String::as_str).unwrap_or("").trim();
            if destination.is_empty() {
                return Err(format!("Choose a local folder for `{id}`."));
            }
            imports.push((id.clone(), destination.to_string()));
        }
        Ok((candidate.clone(), imports))
    }
}

pub fn safe_folder_name(id: &str) -> String {
    let cleaned: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '-'
            }
        })
        .collect();
    if cleaned.trim_matches(['.', '-']).is_empty() {
        "backup".to_string()
    } else {
        cleaned
    }
}

pub fn view(form: &StoreForm) -> Element<'_, StoreFormMessage> {
    match &form.step {
        StoreFormStep::Details => view_details(form),
        StoreFormStep::Import {
            snapshot_ids,
            selected,
            destinations,
            ..
        } => view_import(form, snapshot_ids, selected, destinations),
    }
}

fn field<'a>(
    label: impl Into<std::borrow::Cow<'a, str>> + 'a,
    input: impl Into<Element<'a, StoreFormMessage>>,
    helper: Option<&'a str>,
) -> Element<'a, StoreFormMessage> {
    let mut column = widget::column::with_capacity(2)
        .spacing(4)
        .push(widget::text::caption(label))
        .push(input);
    if let Some(helper) = helper {
        column = column.push(widget::text::caption(helper));
    }
    column.into()
}

fn credential_input<'a>(
    form: &'a StoreForm,
    cred_field: &'a CredField,
) -> Element<'a, StoreFormMessage> {
    let value = form
        .cred_values
        .get(cred_field.key)
        .map(String::as_str)
        .unwrap_or("");
    let placeholder = if form.is_editing() && cred_field.secret {
        "Leave blank to keep saved value"
    } else {
        cred_field.placeholder
    };
    let input: Element<'a, StoreFormMessage> = if cred_field.secret {
        widget::secure_input(placeholder, value, None, true)
            .on_input({
                let key = cred_field.key.to_string();
                move |value| StoreFormMessage::SetCred(key.clone(), value)
            })
            .width(Length::Fill)
            .into()
    } else {
        widget::text_input(placeholder, value)
            .on_input({
                let key = cred_field.key.to_string();
                move |value| StoreFormMessage::SetCred(key.clone(), value)
            })
            .width(Length::Fill)
            .into()
    };
    field(cred_field.label, input, None)
}

fn view_details(form: &StoreForm) -> Element<'_, StoreFormMessage> {
    use cosmic::iced::Alignment;
    let spacing = cosmic::theme::spacing();
    let editing = form.is_editing();
    let essential = form.provider.essential_keys();
    let mut content = widget::column::with_capacity(16).spacing(12);

    content = content.push(field(
        fl!("store-provider"),
        widget::dropdown(
            Provider::ALL.iter().map(|p| p.label()).collect::<Vec<_>>(),
            Some(
                Provider::ALL
                    .iter()
                    .position(|p| *p == form.provider)
                    .unwrap_or(0),
            ),
            |index| StoreFormMessage::SetProvider(index),
        )
        .width(Length::Fill),
        None,
    ));

    content = content.push(field(
        fl!("store-name"),
        widget::text_input(fl!("store-name-placeholder"), form.name.as_str())
            .on_input(StoreFormMessage::SetName)
            .width(Length::Fill),
        None,
    ));

    let url_input: Element<_> = if form.provider == Provider::Local {
        widget::row::with_capacity(2)
            .spacing(8)
            .push(
                widget::text_input(form.provider.url_placeholder(), form.url.as_str())
                    .on_input(StoreFormMessage::SetUrl)
                    .width(Length::Fill),
            )
            .push(
                widget::button::standard(fl!("browse"))
                    .on_press(StoreFormMessage::BrowseUrl),
            )
            .into()
    } else {
        widget::text_input(form.provider.url_placeholder(), form.url.as_str())
            .on_input(StoreFormMessage::SetUrl)
            .width(Length::Fill)
            .into()
    };
    content = content.push(field(fl!("store-url"), url_input, None));

    // Essential provider credentials stay in the simple form (e.g. S3 keys),
    // while optional/advanced ones live under Advanced settings.
    for cred_field in form.provider.cred_fields() {
        if essential.contains(&cred_field.key) {
            content = content.push(credential_input(form, cred_field));
        }
    }

    if editing {
        content = content.push(widget::text::caption(fl!("store-edit-password-note")));
    } else {
        let encrypt_row = widget::row::with_capacity(2)
            .spacing(12)
            .align_y(Alignment::Center)
            .push(widget::text::body(fl!("store-encrypt")).width(Length::Fill))
            .push(widget::toggler(form.encrypted).on_toggle(StoreFormMessage::SetEncrypted));
        content = content.push(encrypt_row);
    }

    if form.encrypted {
        content = content.push(field(
            fl!("store-password"),
            widget::secure_input(
                if editing {
                    "Leave blank to keep saved password"
                } else {
                    "At least 8 characters"
                },
                form.password.as_str(),
                None,
                true,
            )
            .on_input(StoreFormMessage::SetPassword)
            .width(Length::Fill),
            None,
        ));
        content = content.push(field(
            fl!("store-password-confirm"),
            widget::secure_input("Repeat password", form.password_confirm.as_str(), None, true)
                .on_input(StoreFormMessage::SetPasswordConfirm)
                .width(Length::Fill),
            None,
        ));
    }

    content = content.push(
        widget::button::text(format!(
            "{} {}",
            if form.show_advanced { "▾" } else { "▸" },
            fl!("store-advanced")
        ))
        .on_press(StoreFormMessage::ToggleAdvanced),
    );

    if form.show_advanced {
        if editing {
            content = content.push(field(
                fl!("store-storage-name"),
                widget::text::body(form.storage_name.as_str()),
                Some("The Duplicacy storage name is fixed once tasks use this store."),
            ));
        } else {
            content = content.push(field(
                fl!("store-storage-name"),
                widget::text_input("default", form.storage_name.as_str())
                    .on_input(StoreFormMessage::SetStorageName)
                    .width(Length::Fill),
                Some("Used for environment variable names like DUPLICACY_<NAME>_PASSWORD. Must be unique."),
            ));
        }

        for cred_field in form.provider.cred_fields() {
            if !essential.contains(&cred_field.key) {
                content = content.push(credential_input(form, cred_field));
            }
        }

        content = content.push(widget::text::caption(form_static_hint(form.provider)));
        content = content.push(widget::text::caption(form.provider.url_hint()));
        if form.provider == Provider::Sftp {
            content = content.push(widget::text::caption(fl!("store-sftp-hint")));
        }
    }

    if let Some(error) = &form.error {
        content = content.push(error_box(error.as_str()));
    }

    if binding_is_import(form) {
        // Unreachable, kept for clarity.
    }

    let mut actions = widget::row::with_capacity(3)
        .spacing(spacing.space_s)
        .align_y(Alignment::Center);
    let primary_label = if form.verifying {
        fl!("store-verifying")
    } else if editing {
        fl!("save-changes")
    } else {
        fl!("store-verify-continue")
    };
    let verify_button = widget::button::suggested(primary_label);
    actions = actions.push(if form.verifying {
        verify_button
    } else {
        verify_button.on_press(StoreFormMessage::Verify)
    });
    actions = actions.push(
        widget::button::standard(fl!("cancel")).on_press(StoreFormMessage::Cancel),
    );
    if form.allow_save_anyway && !form.verifying {
        actions = actions.push(
            widget::button::standard(fl!("store-save-without-verifying"))
                .on_press(StoreFormMessage::SaveAnyway),
        );
    }
    if form.verifying {
        actions = actions.push(widget::indeterminate_circular());
    }
    content = content.push(actions);

    content.into()
}

fn binding_is_import(_form: &StoreForm) -> bool {
    false
}

fn form_static_hint(_provider: Provider) -> &'static str {
    "A short label to recognize this store, for example Home Storj or NAS."
}

fn view_import<'a>(
    form: &'a StoreForm,
    snapshot_ids: &'a [String],
    selected: &'a [String],
    destinations: &'a BTreeMap<String, String>,
) -> Element<'a, StoreFormMessage> {
    use cosmic::iced::Alignment;
    let spacing = cosmic::theme::spacing();
    let mut content = widget::column::with_capacity(12).spacing(12);

    content = content.push(widget::text::title3(fl!("store-import-title")));
    content = content.push(widget::text::body(fl!("store-import-description")));

    for id in snapshot_ids {
        let is_selected = selected.contains(id);
        let destination = destinations
            .get(id)
            .map(String::as_str)
            .unwrap_or("");
        let mut row = widget::row::with_capacity(2)
            .spacing(spacing.space_s)
            .align_y(Alignment::Center)
            .push(
                widget::Checkbox::new(is_selected)
                    .label(id.as_str())
                    .on_toggle({
                        let id = id.clone();
                        move |_| StoreFormMessage::ImportToggle(id.clone())
                    }),
            );
        if is_selected {
            row = row
                .push(
                    widget::text_input("Local folder", destination)
                        .on_input({
                            let id = id.clone();
                            move |value| StoreFormMessage::ImportDestination(id.clone(), value)
                        })
                        .width(Length::Fill),
                )
                .push(
                    widget::button::standard(fl!("browse")).on_press(
                        StoreFormMessage::ImportBrowse(id.clone()),
                    ),
                )
                .push(
                    widget::button::text(fl!("store-import-use-home")).on_press(
                        StoreFormMessage::ImportUseHome(id.clone()),
                    ),
                );
        }
        content = content.push(row);
    }

    content = content.push(widget::text::caption(fl!("store-import-note")));

    if let Some(error) = &form.error {
        content = content.push(error_box(error.as_str()));
    }

    let actions = widget::row::with_capacity(3)
        .spacing(spacing.space_s)
        .align_y(Alignment::Center)
        .push(
            widget::button::suggested(fl!("store-import-confirm"))
                .on_press(StoreFormMessage::ImportConfirm),
        )
        .push(
            widget::button::standard(fl!("store-import-skip"))
                .on_press(StoreFormMessage::ImportSkip),
        )
        .push(
            widget::button::text(fl!("back")).on_press(StoreFormMessage::ImportBack),
        );
    content = content.push(actions);
    content.into()
}

#[derive(Clone, Debug)]
pub enum StoreFormMessage {
    SetProvider(usize),
    SetName(String),
    SetStorageName(String),
    SetUrl(String),
    SetCred(String, String),
    SetEncrypted(bool),
    SetPassword(String),
    SetPasswordConfirm(String),
    BrowseUrl,
    Verify,
    SaveAnyway,
    Cancel,
    ImportToggle(String),
    ImportDestination(String, String),
    ImportBrowse(String),
    ImportUseHome(String),
    ToggleAdvanced,
    ImportConfirm,
    ImportSkip,
    ImportBack,
}
