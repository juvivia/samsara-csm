
use gloo_net::http::Request;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use js_sys::Uint8Array;

use crate::auth::{self, AuthSession};

const SUPABASE_URL: &str = env!("SUPABASE_URL");
const SUPABASE_KEY: &str = env!("SUPABASE_ANON_KEY");
const PORTRAIT_BUCKET: &str = "portraits";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CloudCharacter {
    pub id: String,
    pub name: String,
    pub sheet_data: Value,
    pub portrait_path: Option<String>,
    #[serde(default)]
    pub user_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CloudProfile {
    pub id: String,
    pub username: String,
}



/// Participante de um combate compartilhado.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CombatCondition {
    pub name: String,
    pub description: String,
}

/// Participante de um combate compartilhado.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CombatParticipant {
    pub character_id: String,
    pub name: String,
    pub user_id: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub condition_name: String,
    #[serde(default)]
    pub condition_description: String,
    #[serde(default)]
    pub conditions: Vec<CombatCondition>,
}

/// Estado único do combate ativo da campanha.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CombatState {
    pub id: i32,
    pub is_active: bool,
    pub participant_user_ids: Vec<String>,
    pub turn_order: Vec<CombatParticipant>,
    pub current_index: usize,
    pub round: u32,
}

pub async fn load_combat_state(session: &AuthSession) -> Result<Option<CombatState>, String> {
    let url = format!(
        "{}/rest/v1/samsara_combat_state?select=id,is_active,participant_user_ids,turn_order,current_index,round&id=eq.1",
        SUPABASE_URL
    );
    let response = Request::get(&url)
        .header("apikey", SUPABASE_KEY)
        .header("Authorization", &format!("Bearer {}", session.access_token))
        .send().await.map_err(|e| e.to_string())?;
    if !response.ok() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(format!("Erro ao consultar combate ({}): {}", status, body));
    }
    let rows: Vec<CombatState> = response.json().await.map_err(|e| e.to_string())?;
    Ok(rows.into_iter().next())
}

pub async fn save_combat_state(session: &AuthSession, state: &CombatState) -> Result<(), String> {
    if session.user.id != MASTER_UID {
        return Err("Apenas a conta Mestre pode controlar os turnos.".into());
    }
    let body = serde_json::json!({
        "id": 1,
        "is_active": state.is_active,
        "participant_user_ids": state.participant_user_ids,
        "turn_order": state.turn_order,
        "current_index": state.current_index,
        "round": state.round,
    });
    let url = format!("{}/rest/v1/samsara_combat_state?on_conflict=id", SUPABASE_URL);
    let response = Request::post(&url)
        .header("apikey", SUPABASE_KEY)
        .header("Authorization", &format!("Bearer {}", session.access_token))
        .header("Content-Type", "application/json")
        .header("Prefer", "resolution=merge-duplicates,return=minimal")
        .json(&body).map_err(|e| e.to_string())?
        .send().await.map_err(|e| e.to_string())?;
    if !response.ok() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(format!("Erro ao salvar combate ({}): {}", status, body));
    }
    Ok(())
}


/// Ficha auxiliar independente para encontros de combate.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CombatSheetCard {
    pub id: String,
    pub name: String,
    pub stats: [i32; 5],
    pub pv: i32,
    pub pv_max: i32,
    pub pm: i32,
    pub pm_max: i32,
}


pub async fn load_master_notes(session: &AuthSession) -> Result<String, String> {
    if session.user.id != MASTER_UID { return Err("Acesso restrito à conta Mestre.".into()); }
    let url=format!("{}/rest/v1/samsara_master_settings?select=notes&id=eq.1",SUPABASE_URL);
    let response=Request::get(&url).header("apikey",SUPABASE_KEY)
        .header("Authorization",&format!("Bearer {}",session.access_token))
        .send().await.map_err(|e|e.to_string())?;
    if !response.ok() { let status=response.status(); let body=response.text().await.unwrap_or_default(); return Err(format!("Erro ao carregar anotações ({}): {}",status,body)); }
    let rows: Vec<serde_json::Value>=response.json().await.map_err(|e|e.to_string())?;
    Ok(rows.first().and_then(|row|row.get("notes")).and_then(|v|v.as_str()).unwrap_or("").to_string())
}

pub async fn save_master_notes(session: &AuthSession, notes: &str) -> Result<(), String> {
    if session.user.id != MASTER_UID { return Err("Acesso restrito à conta Mestre.".into()); }
    let url=format!("{}/rest/v1/samsara_master_settings?id=eq.1",SUPABASE_URL);
    let body=serde_json::json!({"id":1,"notes":notes});
    let response=Request::post(&url).header("apikey",SUPABASE_KEY)
        .header("Authorization",&format!("Bearer {}",session.access_token))
        .header("Content-Type","application/json").header("Prefer","resolution=merge-duplicates,return=minimal")
        .json(&body).map_err(|e|e.to_string())?.send().await.map_err(|e|e.to_string())?;
    if !response.ok() { let status=response.status(); let body=response.text().await.unwrap_or_default(); return Err(format!("Erro ao salvar anotações ({}): {}",status,body)); }
    Ok(())
}

pub async fn list_combat_cards(session: &AuthSession) -> Result<Vec<CombatSheetCard>, String> {
    if session.user.id != MASTER_UID { return Err("Acesso restrito à conta Mestre.".into()); }
    let url = format!("{}/rest/v1/samsara_combat_cards?select=id,name,stats,pv,pv_max,pm,pm_max&order=created_at.asc", SUPABASE_URL);
    let response = Request::get(&url)
        .header("apikey", SUPABASE_KEY)
        .header("Authorization", &format!("Bearer {}", session.access_token))
        .send().await.map_err(|e| e.to_string())?;
    if !response.ok() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(format!("Erro ao carregar fichas de combate ({}): {}", status, body));
    }
    response.json().await.map_err(|e| e.to_string())
}

pub async fn create_combat_card(session: &AuthSession, card: &CombatSheetCard) -> Result<CombatSheetCard, String> {
    if session.user.id != MASTER_UID { return Err("Acesso restrito à conta Mestre.".into()); }
    let body = serde_json::json!({"name":card.name,"stats":card.stats,"pv":card.pv,"pv_max":card.pv_max,"pm":card.pm,"pm_max":card.pm_max});
    let url = format!("{}/rest/v1/samsara_combat_cards", SUPABASE_URL);
    let response = Request::post(&url)
        .header("apikey", SUPABASE_KEY)
        .header("Authorization", &format!("Bearer {}", session.access_token))
        .header("Content-Type", "application/json")
        .header("Prefer", "return=representation")
        .json(&body).map_err(|e| e.to_string())?
        .send().await.map_err(|e| e.to_string())?;
    if !response.ok() {
        let status=response.status(); let body=response.text().await.unwrap_or_default();
        return Err(format!("Erro ao criar ficha de combate ({}): {}",status,body));
    }
    let mut rows: Vec<CombatSheetCard> = response.json().await.map_err(|e| e.to_string())?;
    rows.pop().ok_or_else(|| "O Supabase não retornou a ficha criada.".into())
}

pub async fn update_combat_card(session: &AuthSession, card: &CombatSheetCard) -> Result<(), String> {
    if session.user.id != MASTER_UID { return Err("Acesso restrito à conta Mestre.".into()); }
    let body=serde_json::json!({"name":card.name,"stats":card.stats,"pv":card.pv,"pv_max":card.pv_max,"pm":card.pm,"pm_max":card.pm_max});
    let url=format!("{}/rest/v1/samsara_combat_cards?id=eq.{}",SUPABASE_URL,card.id);
    let response=Request::patch(&url)
        .header("apikey",SUPABASE_KEY)
        .header("Authorization",&format!("Bearer {}",session.access_token))
        .header("Content-Type","application/json")
        .header("Prefer","return=minimal")
        .json(&body).map_err(|e|e.to_string())?
        .send().await.map_err(|e|e.to_string())?;
    if !response.ok() { let status=response.status(); let body=response.text().await.unwrap_or_default(); return Err(format!("Erro ao editar ficha ({}): {}",status,body)); }
    Ok(())
}

pub async fn delete_combat_card(session: &AuthSession, id: &str) -> Result<(), String> {
    if session.user.id != MASTER_UID { return Err("Acesso restrito à conta Mestre.".into()); }
    let url=format!("{}/rest/v1/samsara_combat_cards?id=eq.{}",SUPABASE_URL,id);
    let response=Request::delete(&url)
        .header("apikey",SUPABASE_KEY)
        .header("Authorization",&format!("Bearer {}",session.access_token))
        .send().await.map_err(|e|e.to_string())?;
    if !response.ok() { let status=response.status(); let body=response.text().await.unwrap_or_default(); return Err(format!("Erro ao excluir ficha ({}): {}",status,body)); }
    Ok(())
}

pub const MASTER_UID: &str = "ac5dd4c6-6aa7-47a6-8192-703b44ef3961";

pub async fn list_all_characters(
    session: &AuthSession,
) -> Result<Vec<CloudCharacter>, String> {
    if session.user.id != MASTER_UID {
        return Err("Acesso restrito à conta Mestre.".into());
    }

    let url = format!(
        "{}/rest/v1/characters?select=id,name,sheet_data,portrait_path,user_id&order=created_at.desc",
        SUPABASE_URL
    );
    let response = Request::get(&url)
        .header("apikey", SUPABASE_KEY)
        .header("Authorization", &format!("Bearer {}", session.access_token))
        .header("Cache-Control", "no-cache")
        .send().await.map_err(|e| e.to_string())?;

    if !response.ok() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(format!("Erro ao listar fichas ({}): {}", status, body));
    }
    response.json().await.map_err(|e| e.to_string())
}

pub async fn list_all_profiles(
    session: &AuthSession,
) -> Result<Vec<CloudProfile>, String> {
    if session.user.id != MASTER_UID {
        return Err("Acesso restrito à conta Mestre.".into());
    }

    let url = format!(
        "{}/rest/v1/profiles?select=id,username&order=username.asc",
        SUPABASE_URL
    );
    let response = Request::get(&url)
        .header("apikey", SUPABASE_KEY)
        .header("Authorization", &format!("Bearer {}", session.access_token))
        .header("Cache-Control", "no-cache")
        .send()
        .await
        .map_err(|e| e.to_string())?;

    if !response.ok() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(format!("Erro ao listar contas ({}): {}", status, body));
    }

    response.json().await.map_err(|e| e.to_string())
}

pub async fn update_character_as_master(
    session: &AuthSession,
    character_id: &str,
    name: &str,
    portrait_path: Option<&str>,
    sheet_data: Value,
) -> Result<(), String> {
    if session.user.id != MASTER_UID {
        return Err("Acesso restrito à conta Mestre.".into());
    }
    let body = serde_json::json!({
        "sheet_data": sheet_data
    });
    let url = format!("{}/rest/v1/characters?id=eq.{}&select=id,sheet_data", SUPABASE_URL, character_id);
    let response = Request::patch(&url)
        .header("apikey", SUPABASE_KEY)
        .header("Authorization", &format!("Bearer {}", session.access_token))
        .header("Content-Type", "application/json")
        .header("Prefer", "return=representation")
        .json(&body).map_err(|e| e.to_string())?
        .send().await.map_err(|e| e.to_string())?;
    if !response.ok() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(format!("Erro ao atualizar ficha como Mestre ({}): {}", status, body));
    }
    let updated: Vec<Value> = response.json().await
        .map_err(|e| format!("Não foi possível confirmar a gravação no Supabase: {}", e))?;
    if updated.is_empty() {
        return Err("O Supabase não atualizou nenhuma ficha. Verifique as permissões de Mestre (RLS) na tabela characters.".into());
    }
    if updated[0].get("sheet_data") != Some(&sheet_data) {
        return Err("O Supabase não confirmou os novos estados de fome e sede.".into());
    }
    let _ = (name, portrait_path);
    Ok(())
}

pub async fn delete_character_as_master(
    session: &AuthSession,
    character: &CloudCharacter,
) -> Result<(), String> {
    if session.user.id != MASTER_UID {
        return Err("Acesso restrito à conta Mestre.".into());
    }

    for path in portrait_paths_for_character(character) {
        let url = format!("{}/storage/v1/object/{}/{}", SUPABASE_URL, PORTRAIT_BUCKET, path);
        let response = Request::delete(&url)
            .header("apikey", SUPABASE_KEY)
            .header("Authorization", &format!("Bearer {}", session.access_token))
            .send().await.map_err(|e| e.to_string())?;
        if !response.ok() && response.status() != 404 {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(format!("Erro ao excluir retrato ({}): {}", status, body));
        }
    }

    let url = format!("{}/rest/v1/characters?id=eq.{}", SUPABASE_URL, character.id);
    let response = Request::delete(&url)
        .header("apikey", SUPABASE_KEY)
        .header("Authorization", &format!("Bearer {}", session.access_token))
        .send().await.map_err(|e| e.to_string())?;
    if !response.ok() {
        let body = response.text().await.unwrap_or_default();
        return Err(format!("Erro ao excluir ficha: {}", body));
    }
    Ok(())
}

fn portrait_paths_for_character(character: &CloudCharacter) -> Vec<String> {
    let mut paths = Vec::with_capacity(2);
    if let Some(path) = character.portrait_path.as_deref() {
        paths.push(path.to_string());
    }
    if let Some(path) = character.sheet_data.get("critical_portrait_path").and_then(Value::as_str) {
        if !paths.iter().any(|existing| existing == path) {
            paths.push(path.to_string());
        }
    }
    paths
}

#[cfg(test)]
mod tests {
    use super::*;

    fn character(portrait_path: Option<&str>, critical_portrait_path: Option<&str>) -> CloudCharacter {
        CloudCharacter {
            id: "character-id".into(),
            name: "Personagem".into(),
            sheet_data: serde_json::json!({
                "critical_portrait_path": critical_portrait_path
            }),
            portrait_path: portrait_path.map(str::to_string),
            user_id: "user-id".into(),
        }
    }

    #[test]
    fn deletion_includes_normal_and_critical_portraits_without_duplicates() {
        let character = character(Some("normal.png"), Some("critical.png"));

        assert_eq!(
            portrait_paths_for_character(&character),
            vec!["normal.png".to_string(), "critical.png".to_string()]
        );
    }

    #[test]
    fn deletion_handles_missing_and_reused_portrait_paths() {
        assert_eq!(portrait_paths_for_character(&character(None, Some("critical.png"))), vec!["critical.png"]);
        assert_eq!(portrait_paths_for_character(&character(Some("same.png"), Some("same.png"))), vec!["same.png"]);
    }
}

pub async fn list_own_characters(
    session: &AuthSession,
) -> Result<Vec<CloudCharacter>, String> {
    let url = format!(
        "{}/rest/v1/characters?select=id,name,sheet_data,portrait_path,user_id&user_id=eq.{}&campaign_id=is.null&order=created_at.asc",
        SUPABASE_URL,
        session.user.id
    );

    auth::with_timeout(
        async {
            let response = Request::get(&url)
                .header("apikey", SUPABASE_KEY)
                .header("Authorization", &format!("Bearer {}", session.access_token))
                .header("Cache-Control", "no-cache")
                .send()
                .await
                .map_err(|e| e.to_string())?;

            if !response.ok() {
                let status = response.status();
                let body = response.text().await.unwrap_or_default();
                return Err(format!("Erro ao listar suas fichas ({}): {}", status, body));
            }

            response.json().await.map_err(|e| e.to_string())
        },
        "carregar a lista de fichas",
    )
    .await
}

pub async fn load_character_by_id(
    session: &AuthSession,
    character_id: &str,
) -> Result<Option<CloudCharacter>, String> {
    let url = format!(
        "{}/rest/v1/characters?select=id,name,sheet_data,portrait_path,user_id&id=eq.{}&user_id=eq.{}&campaign_id=is.null&limit=1",
        SUPABASE_URL,
        character_id,
        session.user.id
    );

    auth::with_timeout(
        async {
            let response = Request::get(&url)
                .header("apikey", SUPABASE_KEY)
                .header("Authorization", &format!("Bearer {}", session.access_token))
                .header("Cache-Control", "no-cache")
                .send()
                .await
                .map_err(|e| e.to_string())?;

            if !response.ok() {
                let status = response.status();
                let body = response.text().await.unwrap_or_default();
                return Err(format!("Erro ao carregar ficha ({}): {}", status, body));
            }

            let mut characters: Vec<CloudCharacter> = response
                .json()
                .await
                .map_err(|e| e.to_string())?;
            Ok(characters.pop())
        },
        "carregar a ficha",
    )
    .await
}

pub async fn create_character(
    session: &AuthSession,
    name: &str,
    sheet_data: Value,
) -> Result<CloudCharacter, String> {
    let body = serde_json::json!({
        "user_id": session.user.id,
        "campaign_id": null,
        "name": name,
        "sheet_data": sheet_data,
        "portrait_path": null
    });

    auth::with_timeout(
        async {
            let response = Request::post(&format!("{}/rest/v1/characters", SUPABASE_URL))
                .header("apikey", SUPABASE_KEY)
                .header("Authorization", &format!("Bearer {}", session.access_token))
                .header("Content-Type", "application/json")
                .header("Prefer", "return=representation")
                .json(&body)
                .map_err(|e| e.to_string())?
                .send()
                .await
                .map_err(|e| e.to_string())?;

            if !response.ok() {
                let status = response.status();
                let body = response.text().await.unwrap_or_default();
                return Err(format!("Erro ao criar ficha ({}): {}", status, body));
            }

            let mut characters: Vec<CloudCharacter> = response
                .json()
                .await
                .map_err(|e| e.to_string())?;

            characters
                .pop()
                .ok_or_else(|| "O Supabase não retornou a ficha criada.".to_string())
        },
        "criar uma ficha",
    )
    .await
}

pub async fn update_character(
    session: &AuthSession,
    character_id: &str,
    name: &str,
    portrait_path: Option<&str>,
    sheet_data: Value,
) -> Result<(), String> {
    let body = serde_json::json!({
        "name": name,
        "sheet_data": sheet_data,
        "portrait_path": portrait_path
    });

    let url = format!(
        "{}/rest/v1/characters?id=eq.{}&user_id=eq.{}",
        SUPABASE_URL,
        character_id,
        session.user.id
    );

    let response = Request::patch(&url)
        .header("apikey", SUPABASE_KEY)
        .header(
            "Authorization",
            &format!("Bearer {}", session.access_token),
        )
        .header("Content-Type", "application/json")
        .header("Prefer", "return=minimal")
        .json(&body)
        .map_err(|e| e.to_string())?
        .send()
        .await
        .map_err(|e| e.to_string())?;

    if !response.ok() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(format!(
            "Erro ao atualizar ficha ({}): {}",
            status, body
        ));
    }

    Ok(())
}


pub async fn upload_portrait(
    session: &AuthSession,
    character_id: &str,
    bytes: &[u8],
    content_type: &str,
    extension: &str,
) -> Result<(String, String), String> {
    upload_portrait_named(session, character_id, bytes, content_type, extension, "portrait").await
}

pub async fn upload_critical_portrait(
    session: &AuthSession,
    character_id: &str,
    bytes: &[u8],
    content_type: &str,
    extension: &str,
) -> Result<(String, String), String> {
    upload_portrait_named(session, character_id, bytes, content_type, extension, "portrait_critical").await
}

async fn upload_portrait_named(
    session: &AuthSession,
    character_id: &str,
    bytes: &[u8],
    content_type: &str,
    extension: &str,
    file_name: &str,
) -> Result<(String, String), String> {
    let path = format!("{}/{}/{}.{}", character_id, session.user.id, file_name, extension);
    let url = format!("{}/storage/v1/object/{}/{}", SUPABASE_URL, PORTRAIT_BUCKET, path);
    let body: wasm_bindgen::JsValue = Uint8Array::from(bytes).into();

    let response = Request::post(&url)
        .header("apikey", SUPABASE_KEY)
        .header("Authorization", &format!("Bearer {}", session.access_token))
        .header("Content-Type", content_type)
        .header("x-upsert", "true")
        .body(body)
        .map_err(|e| e.to_string())?
        .send()
        .await
        .map_err(|e| e.to_string())?;

    if !response.ok() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(format!("Erro no Storage ({}): {}", status, body));
    }

    let signed_url = portrait_signed_url(session, &path).await?;
    Ok((path, signed_url))
}
pub async fn portrait_signed_url(
    session: &AuthSession,
    path: &str,
) -> Result<String, String> {
    let url = format!("{}/storage/v1/object/sign/{}/{}", SUPABASE_URL, PORTRAIT_BUCKET, path);
    let body = serde_json::json!({ "expiresIn": 604800 });

    auth::with_timeout(
        async {
            let response = Request::post(&url)
                .header("apikey", SUPABASE_KEY)
                .header("Authorization", &format!("Bearer {}", session.access_token))
                .header("Content-Type", "application/json")
                .json(&body)
                .map_err(|e| e.to_string())?
                .send()
                .await
                .map_err(|e| e.to_string())?;

            if !response.ok() {
                let status = response.status();
                let body = response.text().await.unwrap_or_default();
                return Err(format!("Erro ao gerar link do retrato ({}): {}", status, body));
            }

            let result: Value = response.json().await.map_err(|e| e.to_string())?;
            let signed = result
                .get("signedURL")
                .or_else(|| result.get("signedUrl"))
                .and_then(Value::as_str)
                .ok_or_else(|| "O Supabase não retornou o link do retrato.".to_string())?;

            if signed.starts_with("http://") || signed.starts_with("https://") {
                Ok(signed.to_string())
            } else if signed.starts_with("/storage/v1/") {
                Ok(format!("{}{}", SUPABASE_URL, signed))
            } else if signed.starts_with('/') {
                Ok(format!("{}/storage/v1{}", SUPABASE_URL, signed))
            } else {
                Ok(format!("{}/storage/v1/{}", SUPABASE_URL, signed))
            }
        },
        "carregar os retratos",
    )
    .await
}


}
