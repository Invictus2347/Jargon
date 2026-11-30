use super::*;
impl Runtime {
    pub(super) fn add_current_meanings(
        &self,
        app: &tauri::AppHandle,
        request: &mut jargon_compose::ComposeRequestV1,
        domain: Option<&str>,
    ) -> Result<(), String> {
        if !request.controls.mappings_enabled || request.controls.literal {
            request.definitions.clear();
            return Ok(());
        }
        let meanings = app
            .state::<crate::settings::SettingsState>()
            .with_vault(|vault| {
                let library = MappingRepository::load(vault).map_err(|e| e.to_string())?;
                library
                    .freeze(domain)
                    .and_then(|library| {
                        library.retrieve_meanings(&request.request.text, true, false)
                    })
                    .map_err(|e| e.to_string())
            })?;
        jargon_domain::personalization::attach_meanings(request, meanings)
    }
}
