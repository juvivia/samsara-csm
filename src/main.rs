use leptos::prelude::*;
use serde::{Deserialize, Serialize};
use std::{cell::Cell, rc::Rc};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::{JsFuture, future_to_promise, spawn_local};
use js_sys::{Array, Promise};
use gloo_timers::future::TimeoutFuture;

mod inventory;
mod auth;
mod cloud;
mod master_info;
mod conditions;
mod combat_cards;

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Sheet {
    name: String,
    race: String,
    specialization: String,
    community: String,
    class_name: String,
    level: u8,
    pv: i32,
    san: i32,
    pm: i32,
    #[serde(default)]
    pv_max: i32,
    #[serde(default)]
    san_max: i32,
    #[serde(default)]
    pm_max: i32,
    stats: [i32; 5],
    #[serde(default)]
    test_advantages: Vec<i32>,
    abilities: String,
    capacity: u8,
    notes: String,
    #[serde(default)]
    portrait_path: Option<String>,
    #[serde(default)]
    critical_portrait_path: Option<String>,
    #[serde(default = "inventory::default_inventory_width")]
    pub(crate) inventory_width: u8,
    #[serde(default = "inventory::default_inventory_height")]
    pub(crate) inventory_height: u8,
    #[serde(default)]
    pub(crate) inventory_items: Vec<inventory::InventoryItem>,
    #[serde(default)]
    pub(crate) conditions: Vec<ConditionEntry>,
    #[serde(default = "default_temperature")]
    temperature: i32,
    #[serde(default = "default_survival_state")]
    hunger_state: String,
    #[serde(default = "default_survival_state")]
    thirst_state: String,
}

impl Default for Sheet {
    fn default() -> Self {
        Self {
            name: "Novo personagem".into(),
            race: String::new(),
            specialization: String::new(),
            community: String::new(),
            class_name: String::new(),
            level: 1,
            pv: 0,
            san: 0,
            pm: 0,
            pv_max: 0,
            san_max: 0,
            pm_max: 0,
            stats: [0; 5],
            test_advantages: vec![0; 16],
            abilities: String::new(),
            capacity: 3,
            notes: String::new(),
            portrait_path: None,
            critical_portrait_path: None,
            inventory_width: 6,
            inventory_height: 6,
            inventory_items: Vec::new(),
            conditions: default_conditions(),
            temperature: default_temperature(),
            hunger_state: default_survival_state(),
            thirst_state: default_survival_state(),
        }
    }
}

fn default_temperature() -> i32 { 20 }
fn current_temperature(sheet: &Sheet) -> i32 {
    sheet.temperature
}
fn default_survival_state() -> String { "Normal".into() }

fn next_survival_stage(current: &str, stages: &[&str]) -> String {
    match stages.iter().position(|stage| *stage == current) {
        Some(index) => stages.get((index + 1).min(stages.len() - 1)).unwrap_or(&current).to_string(),
        None => current.to_string(),
    }
}


fn handle_portrait_change(
    ev: web_sys::Event,
    is_critical: bool,
    crop_source: RwSignal<Option<String>>,
    crop_zoom: RwSignal<f64>,
    crop_x: RwSignal<f64>,
    crop_y: RwSignal<f64>,
    crop_target_critical: RwSignal<bool>,
    portrait_manager_open: RwSignal<bool>,
    save_status: RwSignal<String>,
) {
    let input = ev.target().and_then(|target| target.dyn_into::<web_sys::HtmlInputElement>().ok());
    let file = input.and_then(|input| input.files().and_then(|files| files.get(0)));
    let Some(file) = file else { return; };

    let mime = file.type_();
    if !["image/jpeg", "image/png", "image/webp"].contains(&mime.as_str()) {
        save_status.set("Formato inválido. Use JPG, PNG ou WEBP.".to_string());
        return;
    }
    if file.size() > 5.0 * 1024.0 * 1024.0 {
        save_status.set("A imagem deve ter no máximo 5 MB.".to_string());
        return;
    }

    match web_sys::Url::create_object_url_with_blob(&file) {
        Ok(url) => {
            crop_source.set(Some(url));
            crop_zoom.set(1.0);
            crop_x.set(0.0);
            crop_y.set(0.0);
            crop_target_critical.set(is_critical);
            portrait_manager_open.set(false);
            save_status.set("Ajuste o enquadramento e confirme o recorte.".to_string());
        }
        Err(_) => save_status.set("Não foi possível abrir a imagem selecionada.".to_string()),
    }
}

fn confirm_portrait_crop(
    source_url: String,
    zoom: f64,
    offset_x: f64,
    offset_y: f64,
    session: auth::AuthSession,
    character_id: String,
    sheet: RwSignal<Sheet>,
    save_status: RwSignal<String>,
    portrait_url: RwSignal<Option<String>>,
    critical_portrait_url: RwSignal<Option<String>>,
    portrait_uploading: RwSignal<bool>,
    portrait_load_retry: RwSignal<bool>,
    critical_portrait_load_retry: RwSignal<bool>,
    crop_source: RwSignal<Option<String>>,
    is_critical: bool,
) {
    let image = match web_sys::HtmlImageElement::new() {
        Ok(image) => image,
        Err(_) => {
            save_status.set("Não foi possível preparar o recorte.".to_string());
            return;
        }
    };

    let image_for_load = image.clone();
    let source_for_load = source_url.clone();
    let onload = Closure::<dyn FnMut()>::new(move || {
        let result = (|| -> Result<Vec<u8>, String> {
            let canvas = web_sys::window()
                .ok_or("Navegador indisponível.".to_string())?
                .document()
                .ok_or("Documento indisponível.".to_string())?
                .create_element("canvas")
                .map_err(|_| "Não foi possível criar a imagem recortada.".to_string())?
                .dyn_into::<web_sys::HtmlCanvasElement>()
                .map_err(|_| "Canvas indisponível.".to_string())?;

            // Recorte vertical padrão em alta resolução (7:10).
            let out_w = 700.0;
            let out_h = 1000.0;
            canvas.set_width(out_w as u32);
            canvas.set_height(out_h as u32);
            let ctx = canvas.get_context("2d")
                .map_err(|_| "Não foi possível preparar o recorte.".to_string())?
                .ok_or("Canvas 2D indisponível.".to_string())?
                .dyn_into::<web_sys::CanvasRenderingContext2d>()
                .map_err(|_| "Canvas 2D indisponível.".to_string())?;

            let iw = image_for_load.natural_width() as f64;
            let ih = image_for_load.natural_height() as f64;
            if iw <= 0.0 || ih <= 0.0 {
                return Err("A imagem selecionada é inválida.".to_string());
            }
            let scale = (out_w / iw).max(out_h / ih) * zoom;
            let draw_w = iw * scale;
            let draw_h = ih * scale;
            // Deslocamento positivo move a imagem para a direita/baixo,
            // igual ao movimento percebido na prévia.
            let x = (out_w - draw_w) * 0.5 + (offset_x / 100.0) * out_w;
            let y = (out_h - draw_h) * 0.5 + (offset_y / 100.0) * out_h;
            ctx.draw_image_with_html_image_element_and_dw_and_dh(
                &image_for_load, x, y, draw_w, draw_h
            ).map_err(|_| "Não foi possível recortar a imagem.".to_string())?;

            let data_url = canvas.to_data_url_with_type("image/png")
                .map_err(|_| "Não foi possível gerar a imagem recortada.".to_string())?;
            let encoded = data_url.split_once(',')
                .map(|(_, data)| data)
                .ok_or("Formato de imagem recortada inválido.".to_string())?;
            let binary = web_sys::window()
                .ok_or("Navegador indisponível.".to_string())?
                .atob(encoded)
                .map_err(|_| "Não foi possível converter o recorte.".to_string())?;

            // atob() retorna uma binary string: cada caractere representa
            // exatamente um byte (0..=255). String::bytes() produziria os
            // bytes UTF-8 desses caracteres e corromperia valores >= 128.
            // Converter cada caractere diretamente para u8 preserva o PNG.
            Ok(binary.chars().map(|character| character as u8).collect())
        })();

        match result {
            Ok(bytes) => {
                let session = session.clone();
                let character_id = character_id.clone();
                let sheet = sheet.clone();
                let save_status = save_status.clone();
                let portrait_url = portrait_url.clone();
                let critical_portrait_url = critical_portrait_url.clone();
                let portrait_uploading = portrait_uploading.clone();
                let portrait_load_retry = portrait_load_retry.clone();
                let critical_portrait_load_retry = critical_portrait_load_retry.clone();
                let crop_source = crop_source.clone();
                spawn_local(async move {
                    let upload = if is_critical {
                        cloud::upload_critical_portrait(
                            &session, &character_id, &bytes, "image/png", "png"
                        ).await
                    } else {
                        cloud::upload_portrait(
                            &session, &character_id, &bytes, "image/png", "png"
                        ).await
                    };

                    match upload {
                        Ok((path, url)) => {
                            if is_critical {
                                sheet.update(|s| s.critical_portrait_path = Some(path));
                                critical_portrait_load_retry.set(false);
                                critical_portrait_url.set(Some(url));
                                save_status.set("Portrait crítico enviado. Clique em Salvar ficha para confirmar.".to_string());
                            } else {
                                sheet.update(|s| s.portrait_path = Some(path));
                                portrait_load_retry.set(false);
                                portrait_url.set(Some(url));
                                save_status.set("Retrato normal enviado. Clique em Salvar ficha para confirmar.".to_string());
                            }
                            crop_source.set(None);
                        }
                        Err(error) => save_status.set(format!("Erro ao enviar imagem: {}", error)),
                    }
                    portrait_uploading.set(false);
                });
            }
            Err(error) => {
                save_status.set(error);
                portrait_uploading.set(false);
            }
        }
    });
    image.set_onload(Some(onload.as_ref().unchecked_ref()));
    onload.forget();
    portrait_uploading.set(true);
    save_status.set("Preparando recorte...".to_string());
    image.set_src(&source_for_load);
}

async fn prepare_account(
    session: auth::AuthSession,
) -> Result<(auth::AuthSession, Sheet, String, Vec<(cloud::CloudCharacter, Option<String>)>), String> {
    let mut characters = cloud::list_own_characters(&session).await?;

    if characters.is_empty() {
        let default_sheet = Sheet::default();
        let data = serde_json::to_value(&default_sheet).map_err(|e| e.to_string())?;
        let created = cloud::create_character(&session, &default_sheet.name, data).await?;
        characters.push(created);
    }

    let preferred_id = load_active_character_id(&session.user.id);
    let character = preferred_id
        .as_ref()
        .and_then(|id| characters.iter().find(|character| &character.id == id))
        .cloned()
        .unwrap_or_else(|| characters[0].clone());

    save_active_character_id(&session.user.id, &character.id);

    let stored_portrait_path = character.portrait_path.clone();
    let mut sheet = serde_json::from_value::<Sheet>(character.sheet_data.clone())
        .unwrap_or_default();
    if sheet.conditions.is_empty() {
        sheet.conditions = default_conditions();
    }
    if sheet.portrait_path.is_none() {
        sheet.portrait_path = stored_portrait_path;
    }

    let player_characters = sign_player_character_portraits(&session, characters).await;
    Ok((session, sheet, character.id, player_characters))
}

fn save_sheet(sheet: &Sheet) {
    if let (Some(storage), Ok(json)) = (
        web_sys::window().and_then(|w| w.local_storage().ok().flatten()),
        serde_json::to_string(sheet),
    ) {
        let _ = storage.set_item("etheris-sheet-v1", &json);
    }
}

fn active_character_storage_key(user_id: &str) -> String {
    format!("samsara-active-character-{}", user_id)
}

fn load_active_character_id(user_id: &str) -> Option<String> {
    let storage = web_sys::window()?.local_storage().ok()??;
    storage.get_item(&active_character_storage_key(user_id)).ok().flatten()
}

fn save_active_character_id(user_id: &str, character_id: &str) {
    if let Some(storage) = web_sys::window().and_then(|window| window.local_storage().ok().flatten()) {
        let _ = storage.set_item(&active_character_storage_key(user_id), character_id);
    }
}

const MASTER_REQUEST_CONCURRENCY: usize = 4;
const SESSION_REFRESH_INTERVAL_MS: i32 = 45 * 60 * 1000;

async fn update_master_characters_concurrently(
    session: &auth::AuthSession,
    characters: Vec<cloud::CloudCharacter>,
) -> Result<Vec<(cloud::CloudCharacter, Result<(), String>)>, String> {
    let mut results = Vec::with_capacity(characters.len());
    for batch in characters.chunks(MASTER_REQUEST_CONCURRENCY) {
        let promises = Array::new();
        for character in batch {
            let current_session = session.clone();
            let current_character = character.clone();
            let promise = future_to_promise(async move {
                let result = cloud::update_character_as_master(
                    &current_session,
                    &current_character.id,
                    &current_character.name,
                    current_character.portrait_path.as_deref(),
                    current_character.sheet_data,
                ).await;
                Ok(match result {
                    Ok(()) => JsValue::NULL,
                    Err(error) => JsValue::from_str(&error),
                })
            });
            promises.push(promise.as_ref());
        }

        let resolved = JsFuture::from(Promise::all(&promises))
            .await
            .map_err(|error| format!("Não foi possível aguardar as gravações em lote: {:?}", error))?;
        let resolved = Array::from(&resolved);
        if resolved.length() as usize != batch.len() {
            return Err("O Supabase retornou um resultado incompleto para as gravações em lote.".into());
        }
        results.extend(batch.iter().cloned().zip(resolved.iter()).map(|(character, value)| {
            if value.is_null() {
                (character, Ok(()))
            } else if let Some(error) = value.as_string() {
                (character, Err(error))
            } else {
                (character, Err("O Supabase retornou um erro de gravação inválido.".into()))
            }
        }));
    }
    Ok(results)
}

async fn sign_portrait_paths_concurrently(
    session: &auth::AuthSession,
    paths: Vec<String>,
) -> Result<Vec<Result<String, String>>, String> {
    let mut results = Vec::with_capacity(paths.len());
    for batch in paths.chunks(MASTER_REQUEST_CONCURRENCY) {
        let promises = Array::new();
        for path in batch {
            let current_session = session.clone();
            let current_path = path.clone();
            let promise = future_to_promise(async move {
                let result = cloud::portrait_signed_url(&current_session, &current_path).await;
                let encoded = Array::of2(
                    &JsValue::from_bool(result.is_ok()),
                    &JsValue::from_str(result.as_deref().unwrap_or_else(|error| error)),
                );
                Ok(encoded.into())
            });
            promises.push(promise.as_ref());
        }

        let resolved = JsFuture::from(Promise::all(&promises))
            .await
            .map_err(|error| format!("Não foi possível aguardar os links de retrato em lote: {:?}", error))?;
        let resolved = Array::from(&resolved);
        if resolved.length() as usize != batch.len() {
            return Err("O Supabase retornou um resultado incompleto para os links de retrato.".into());
        }
        for value in resolved.iter() {
            let entry = Array::from(&value);
            let ok = entry.get(0).as_bool()
                .ok_or_else(|| "O Supabase retornou um resultado inválido para um retrato.".to_string())?;
            let result = entry.get(1).as_string()
                .ok_or_else(|| "O Supabase retornou um link de retrato inválido.".to_string())?;
            results.push(if ok { Ok(result) } else { Err(result) });
        }
    }
    Ok(results)
}

async fn sign_player_character_portraits(
    session: &auth::AuthSession,
    characters: Vec<cloud::CloudCharacter>,
) -> Vec<(cloud::CloudCharacter, Option<String>)> {
    let paths = characters.iter()
        .filter_map(|character| character.portrait_path.clone())
        .collect::<Vec<_>>();
    let signed = sign_portrait_paths_concurrently(session, paths).await.unwrap_or_default();
    let mut signed_index = 0usize;

    characters.into_iter().map(|character| {
        let portrait_url = if character.portrait_path.is_some() {
            let url = signed.get(signed_index)
                .and_then(|result| result.as_ref().ok())
                .cloned();
            signed_index += 1;
            url
        } else {
            None
        };
        (character, portrait_url)
    }).collect()
}

fn load_color_theme(character_id: &str) -> String {
    let storage_key = format!("samsara-color-theme-{}", character_id);
    web_sys::window()
        .and_then(|w| w.local_storage().ok().flatten())
        .and_then(|storage| storage.get_item(&storage_key).ok().flatten())
        .filter(|theme| matches!(theme.as_str(), "green" | "blue" | "red" | "yellow" | "purple" | "mono"))
        .unwrap_or_else(|| "green".to_string())
}

fn specialization_options_for_race(race: &str) -> Vec<&'static str> {
    match race {
        "Humano" => vec!["Amalgamos", "Flagelos", "Aplicadores", "Suplícios"],
        "Áureo" => vec!["Místico", "Corpóreo"],
        "Pesadelo" => vec!["Rei", "Dama", "Valete"],
        _ => vec![],
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub(crate) struct ConditionEntry {
    pub(crate) name: String,
    pub(crate) description: String,
}

pub(crate) fn default_conditions() -> Vec<ConditionEntry> {
    vec![
        ConditionEntry { name: "Enjoado".into(), description: "Seu personagem pode realizar apenas uma destas opções por turno: uma ação padrão ou uma ação de movimento. Não pode realizar ambas no mesmo turno.".into() },
        ConditionEntry { name: "Silenciado".into(), description: "Seu personagem não poderá realizar nenhuma ação que envolva custo de PM.".into() },
        ConditionEntry { name: "Atordoado".into(), description: "Seu personagem poderá realizar apenas ações de movimento, com metade da distância comum.".into() },
        ConditionEntry { name: "Esfolado".into(), description: "Toda vez que realizar um ataque, seu personagem deverá fazer um teste de Resistir, com DT definida pelo mestre. Se passar, realiza o ataque normalmente. Se falhar, fica desmaiado por 1d4 rodadas.".into() },
        ConditionEntry { name: "Sangrando".into(), description: "Com um ferimento aberto. No início de seus turnos, o personagem deve fazer um teste de Físico (DT 20). Se passar, estabiliza e remove essa condição. Se falhar, perde 1d6 pontos de vida e continua sangrando.".into() },
        ConditionEntry { name: "Fadiga (sede)".into(), description: "Quando estiver com \"sede\" terá -1 de VEL, e se chegar a \"Desidratado\" aumenta para -2 de VEL.".into() },
        ConditionEntry { name: "Fadiga (fome)".into(), description: "Quando estiver com \"fome\" terá -1 de FIS e se chegar a \"Desnutrição\" aumenta para -2 de FIS.".into() },
        ConditionEntry { name: "Hipotermia".into(), description: "A 10 °C: tem desvantagem em qualquer teste de FIS e HAB. A 0 °C: se não conseguir se esquentar em 1d4 rodadas (ou em 3 ações fora de combate), sofre 3d6 de dano por rodada; alternativamente, o dano pode ser aplicado a cada 2 horas.".into() },
        ConditionEntry { name: "Hipertermia".into(), description: "A 35 °C: tem desvantagem em qualquer teste de INT e DOM. A 40 °C: em combate, seu movimento é reduzido à metade; fora de combate, não consegue andar mais de 20 metros por hora.".into() },
        ConditionEntry { name: "Molhado".into(), description: "diminui sua temperatura em 10 imediatamente, caso esteja abaixo de 10 graus, você toma 1d6 de dano de frio, e se enquanto frio, se mantiver molhado ou se molhar novamente, fica resfriado.".into() },
        ConditionEntry { name: "Resfriado".into(), description: "Diminui seu atributo de FIS e VEL em 1, e diminui 1 vantagem em todos os testes físicos.".into() },
        ConditionEntry { name: "Abalado".into(), description: "O personagem sofre -1d6 em testes de DOM ou INT, se ficar abalado novamente, fica apavorado.".into() },
        ConditionEntry { name: "Apavorado".into(), description: "O personagem sofre -2d6 em testes de DOM ou INT, e deve fugir da fonte do medo da maneira mais eficiente possível.".into() },
        ConditionEntry { name: "Agarrado".into(), description: "O personagem fica imóvel e sofre -1d6 em testes de ataque e só pode atacar com armas leves, se outra pessoa tentar acertar o alvo que está agarrando, pode ser que acerte a pessoa errada. (DT aumenta para acertar, se errar acerta a vítima)".into() },
        ConditionEntry { name: "Machucado".into(), description: "O personagem tem menos da metade de seus pontos de vida totais.".into() },
        ConditionEntry { name: "Morrendo".into(), description: "Quando um personagem chega a 0 PV, o mestre rolará 1d20 a cada rodada, o resultado irá retirar da vida atual, e caso esse valor ultrapasse o dobro da vida total, o personagem morre. O player pode fazer um teste de Resistir com DT alta para acabar com o sangramento, mas ainda ficará inconsciente. Se o personagem entrar em Morrendo mais de uma vez na mesma cena, aumenta +1d20 no sangramento. Outra pessoa pode ajudar a encerrar o sangramento fazendo testes de Medicina.".into() },
        ConditionEntry { name: "Inconsciente".into(), description: "O personagem fica imóvel, e não pode realizar ações, até ser socorrido por alguém.".into() },
    ]
}

fn conditions_library_from_characters<'a>(
    characters: impl IntoIterator<Item = &'a cloud::CloudCharacter>,
) -> Vec<ConditionEntry> {
    let mut library = default_conditions();
    for character in characters {
        let parsed = character.sheet_data.get("conditions")
            .and_then(|value| serde_json::from_value::<Vec<ConditionEntry>>(value.clone()).ok())
            .filter(|items| !items.is_empty())
            .unwrap_or_else(default_conditions);
        for condition in parsed {
            if condition.name.eq_ignore_ascii_case("cagada") {
                continue;
            }
            if !library.iter().any(|existing| existing.name.eq_ignore_ascii_case(&condition.name)) {
                library.push(condition);
            }
        }
    }
    library.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    library
}

#[derive(Clone, Serialize, Deserialize)]
struct SkillEntry {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    children: Vec<SkillEntry>,
}

fn load_skill_items(raw: &str) -> Vec<SkillEntry> {
    if let Ok(items) = serde_json::from_str::<Vec<SkillEntry>>(raw) {
        return items;
    }
    if let Ok(items) = serde_json::from_str::<Vec<(String, String)>>(raw) {
        return items.into_iter().map(|(name, description)| SkillEntry {
            name,
            description,
            children: Vec::new(),
        }).collect();
    }
    raw.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .filter_map(|line| {
            if let Some((name, description)) = line.split_once("::") {
                let name = name.trim();
                if name.is_empty() { None } else {
                    Some(SkillEntry {
                        name: name.to_string(),
                        description: decode_skill_description(description.trim()),
                        children: Vec::new(),
                    })
                }
            } else {
                Some(SkillEntry {
                    name: line.to_string(),
                    description: String::new(),
                    children: Vec::new(),
                })
            }
        })
        .collect()
}

fn remove_skill_entry(items: &mut Vec<SkillEntry>, name: &str) -> bool {
    if let Some(index) = items.iter().position(|item| item.name == name) {
        items.remove(index);
        return true;
    }
    for item in items.iter_mut() {
        if let Some(index) = item.children.iter().position(|child| child.name == name) {
            item.children.remove(index);
            return true;
        }
    }
    false
}

fn reorder_skill_entry(items: &mut Vec<SkillEntry>, source_name: &str, target_name: &str, after: bool) -> bool {
    if source_name == target_name { return false; }
    let Some(source_index) = items.iter().position(|item| item.name == source_name) else {
        return false;
    };
    let source = items.remove(source_index);
    let Some(target_index) = items.iter().position(|item| item.name == target_name) else {
        items.insert(source_index.min(items.len()), source);
        return false;
    };
    let insert_index = target_index + usize::from(after);
    items.insert(insert_index, source);
    true
}

#[derive(Clone, PartialEq)]
enum SkillDropPreview {
    Before(String),
    After(String),
    Merge(String),
    Split(String, String),
}

#[derive(Clone, Copy, PartialEq)]
enum SkillDropZone {
    Before,
    After,
    Merge,
}

/// Divide o cartão em três zonas estáveis: inserir antes, mesclar ou inserir depois.
/// O preview não altera as dimensões do cartão, então a geometria não oscila durante o drag.
fn skill_drop_zone(element: &web_sys::Element, pointer_y: f64) -> SkillDropZone {
    let rect = element.get_bounding_client_rect();
    let height = rect.height().max(1.0);
    let relative_y = pointer_y - rect.top();
    let edge_size = height * 0.32;

    if relative_y <= edge_size {
        SkillDropZone::Before
    } else if relative_y >= height - edge_size {
        SkillDropZone::After
    } else {
        SkillDropZone::Merge
    }
}

/// A lista só assume o evento quando o ponteiro está no espaço vazio entre/ao redor dos cards.
fn skill_list_is_drop_gap_target(ev: &web_sys::DragEvent) -> bool {
    let Some(list) = ev.current_target()
        .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
    else {
        return false;
    };

    let list_rect = list.get_bounding_client_rect();
    let pointer_x = f64::from(ev.client_x());
    let pointer_y = f64::from(ev.client_y());

    if pointer_x < list_rect.left()
        || pointer_x > list_rect.right()
        || pointer_y < list_rect.top()
        || pointer_y > list_rect.bottom()
    {
        return false;
    }

    let mut next = list.first_element_child();
    while let Some(element) = next {
        next = element.next_element_sibling();
        if element.get_attribute("data-skill-name").is_none() {
            continue;
        }

        let rect = element.get_bounding_client_rect();
        if pointer_x >= rect.left()
            && pointer_x <= rect.right()
            && pointer_y >= rect.top()
            && pointer_y <= rect.bottom()
        {
            return false;
        }
    }

    true
}

/// Em um gap, usa o ponto médio entre os cartões para decidir em qual lado inserir.
fn skill_drop_position_from_list(
    list: &web_sys::Element,
    pointer_y: i32,
) -> Option<SkillDropPreview> {
    let mut next = list.first_element_child();
    let mut previous: Option<(String, f64)> = None;

    while let Some(element) = next {
        next = element.next_element_sibling();
        let Some(name) = element.get_attribute("data-skill-name") else {
            continue;
        };
        let rect = element.get_bounding_client_rect();
        let top = rect.top();
        let bottom = top + rect.height();
        let y = f64::from(pointer_y);

        // No vão real entre dois cards, ativa o preview de divisão.
        if let Some((previous_name, previous_bottom)) = previous.as_ref() {
            if y >= *previous_bottom && y <= top {
                return Some(SkillDropPreview::Split(previous_name.clone(), name));
            }
        }

        if y < top + rect.height() / 2.0 {
            return Some(SkillDropPreview::Before(name));
        }

        previous = Some((name, bottom));
    }

    previous.map(|(name, _)| SkillDropPreview::After(name))
}

fn detach_skill_entry(items: &mut Vec<SkillEntry>, folder_name: &str, child_name: &str) -> bool {
    let Some(folder_index) = items.iter().position(|item| item.name == folder_name && !item.children.is_empty()) else {
        return false;
    };
    let Some(child_index) = items[folder_index].children.iter().position(|child| child.name == child_name) else {
        return false;
    };

    let child = items[folder_index].children.remove(child_index);
    items.insert(folder_index + 1, child);

    // Pastas vazias não possuem representação própria no modelo atual.
    if items[folder_index].children.is_empty() {
        items.remove(folder_index);
    }
    true
}

fn merge_skill_entries(items: &mut Vec<SkillEntry>, source_name: &str, target_name: &str) -> bool {
    if source_name == target_name { return false; }
    let Some(source_index) = items.iter().position(|item| item.name == source_name) else {
        return false;
    };
    let Some(target_index) = items.iter().position(|item| item.name == target_name) else {
        return false;
    };
    if source_index == target_index { return false; }

    let source = items.remove(source_index);
    let adjusted_target = if source_index < target_index { target_index - 1 } else { target_index };
    let folder_number = items.len() + 1;
    let target = &mut items[adjusted_target];

    if target.children.is_empty() {
        let original_target = SkillEntry {
            name: target.name.clone(),
            description: target.description.clone(),
            children: Vec::new(),
        };
        target.name = format!("Pasta {}", folder_number);
        target.description.clear();
        target.children = vec![original_target, source];
    } else {
        target.children.push(source);
    }
    true
}

fn decode_skill_description(description: &str) -> String {
    description.replace("\\n", "\n")
}

fn persist_combat_state(
    session: auth::AuthSession,
    state: cloud::CombatState,
    state_signal: RwSignal<Option<cloud::CombatState>>,
    error_signal: RwSignal<String>,
) {
    spawn_local(async move {
        match cloud::save_combat_state(&session, &state).await {
            Ok(()) => {
                state_signal.set(Some(state));
                error_signal.set(String::new());
            }
            Err(error) => error_signal.set(error),
        }
    });
}

#[component]
fn SheetApp(
    initial_sheet: Sheet,
    session: auth::AuthSession,
    character_id: String,
    initial_player_characters: Vec<(cloud::CloudCharacter, Option<String>)>,
    on_logout: Callback<()>,
) -> impl IntoView {
    let initial_portrait_path = initial_sheet.portrait_path.clone();
    let initial_critical_portrait_path = initial_sheet.critical_portrait_path.clone();
    let own_sheet = RwSignal::new(initial_sheet.clone());
    let own_character_id = RwSignal::new(character_id.clone());
    let own_portrait_path = RwSignal::new(initial_portrait_path.clone());
    let own_critical_portrait_path = RwSignal::new(initial_critical_portrait_path.clone());
    let player_characters = RwSignal::new(initial_player_characters);
    let sheet = RwSignal::new(initial_sheet);
    // Handles Copy evitam que closures internas do view! movam dados não-Copy.
    let session = RwSignal::new(session);
    let character_id = RwSignal::new(character_id);
    let save_status = RwSignal::new(String::new());
    let saving = RwSignal::new(false);
    let create_sheet_confirmation_open = RwSignal::new(false);
    let is_master = session.get_untracked().user.id == cloud::MASTER_UID;
    let initial_master_mode = if is_master {
        web_sys::window()
            .and_then(|window| window.local_storage().ok().flatten())
            .and_then(|storage| storage.get_item("samsara-interface-mode").ok().flatten())
            .map(|mode| mode != "player")
            .unwrap_or(true)
    } else {
        false
    };
    let tab = RwSignal::new(if initial_master_mode { 3usize } else { 0usize });
    let resource_editing = RwSignal::new(false);
    let skill_name = RwSignal::new(String::new());
    let skill_description = RwSignal::new(String::new());
    let skill_form_open = RwSignal::new(false);
    let condition_search = RwSignal::new(String::new());
    let expanded_skill_folders = RwSignal::new(Vec::<String>::new());
    let editing_skills = RwSignal::new(Vec::<String>::new());
    let skill_dragging = RwSignal::new(false);
    let skill_drop_position = RwSignal::new(None::<SkillDropPreview>);
    let skill_drag_source = RwSignal::new(None::<String>);
    let skill_reordering = RwSignal::new(false);
    // Estado separado para o gesto de arrastar por pressão longa no mobile.
    let touch_skill_candidate = RwSignal::new(None::<(String, f64, f64, f64)>);
    let touch_skill_active = RwSignal::new(false);
    let portrait_url = RwSignal::new(None::<String>);
    let critical_portrait_url = RwSignal::new(None::<String>);
    let portrait_load_retry = RwSignal::new(false);
    let critical_portrait_load_retry = RwSignal::new(false);
    let portrait_uploading = RwSignal::new(false);
    let portrait_manager_open = RwSignal::new(false);
    let crop_target_critical = RwSignal::new(false);
    let crop_source = RwSignal::new(None::<String>);
    let crop_zoom = RwSignal::new(1.0f64);
    let crop_x = RwSignal::new(0.0f64);
    let crop_y = RwSignal::new(0.0f64);
    let selected_theme = RwSignal::new(load_color_theme(&character_id.get()));
    let theme_picker_open = RwSignal::new(false);
    let viewing_as_master = RwSignal::new(false);
    let viewing_master_owner_id = RwSignal::new(None::<String>);
    let master_characters = RwSignal::new(Vec::<(cloud::CloudCharacter, Option<String>)>::new());
    let master_profiles = RwSignal::new(Vec::<cloud::CloudProfile>::new());
    let master_temperature = RwSignal::new(20i32);
    let master_loading = RwSignal::new(false);
    let master_advancing_time = RwSignal::new(false);
    let master_saving = RwSignal::new(false);
    let master_survival_saving = RwSignal::new(false);
    let master_roster_polling = RwSignal::new(false);
    let master_roster_revision = RwSignal::new(0u64);
    let conditions_last_refreshed = RwSignal::new(js_sys::Date::now());
    let master_error = RwSignal::new(String::new());
    let master_delete_pending = RwSignal::new(String::new());
    let master_mode = RwSignal::new(initial_master_mode);
    let combat_setup_open = RwSignal::new(false);
    let combat_selected = RwSignal::new(Vec::<String>::new());
    let combat_state = RwSignal::new(None::<cloud::CombatState>);
    let combat_error = RwSignal::new(String::new());
    let turn_popup_open = RwSignal::new(false);
    let popup_scroll_y = RwSignal::new(None::<f64>);

    // Bloqueia a página por trás do popup, mantendo a posição original.
    // O próprio popup continua rolável quando seu conteúdo excede a tela.
    Effect::new(move |_| {
        let popup_visible = turn_popup_open.get() && !master_mode.get();

        if popup_visible {
            if popup_scroll_y.get_untracked().is_none() {
                if let Some(window) = web_sys::window() {
                    let scroll_y = window.scroll_y().unwrap_or(0.0);

                    if let Some(document) = window.document() {
                        if let Some(root) = document.document_element() {
                            if let Ok(root) = root.dyn_into::<web_sys::HtmlElement>() {
                                let _ = root.class_list().add_1("turn-popup-scroll-lock");
                            }
                        }

                        if let Some(body) = document.body() {
                            let _ = body.class_list().add_1("turn-popup-scroll-lock");
                            let _ = body.style().set_property(
                                "--turn-popup-scroll-y",
                                &format!("-{}px", scroll_y),
                            );
                        }
                    }

                    popup_scroll_y.set(Some(scroll_y));
                }
            }
        } else if let Some(scroll_y) = popup_scroll_y.get_untracked() {
            if let Some(window) = web_sys::window() {
                if let Some(document) = window.document() {
                    if let Some(root) = document.document_element() {
                        if let Ok(root) = root.dyn_into::<web_sys::HtmlElement>() {
                            let _ = root.class_list().remove_1("turn-popup-scroll-lock");
                        }
                    }

                    if let Some(body) = document.body() {
                        let _ = body.class_list().remove_1("turn-popup-scroll-lock");
                        let _ = body.style().remove_property("--turn-popup-scroll-y");
                    }
                }

                window.scroll_to_with_x_and_y(0.0, scroll_y);
            }

            popup_scroll_y.set(None);
        }
    });
    let turn_popup_key = RwSignal::new(String::new());
    let turn_popup_participant = RwSignal::new(None::<cloud::CombatParticipant>);
    let expanded_turn_player = RwSignal::new(String::new());
    let conditions_library = RwSignal::new(default_conditions());
    let master_info_notes = RwSignal::new(String::new());
    let combat_cards = RwSignal::new(Vec::<cloud::CombatSheetCard>::new());
    let combat_card_name = RwSignal::new(String::new());
    let combat_card_pv = RwSignal::new(10i32);
    let combat_card_pv_max = RwSignal::new(10i32);
    let combat_card_pm = RwSignal::new(5i32);
    let combat_card_pm_max = RwSignal::new(5i32);
    let combat_card_stats = RwSignal::new([0i32; 5]);
    let combat_card_form_open = RwSignal::new(false);
    let combat_cards_loading = RwSignal::new(false);
    let combat_cards_error = RwSignal::new(String::new());
    let combat_cards_saving = RwSignal::new(false);
    Effect::new(move |_| {
        let storage_key = format!("samsara-color-theme-{}", character_id.get());
        if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
            let _ = storage.set_item(&storage_key, &selected_theme.get());
        }
    });

    if let Some(path) = own_portrait_path.get_untracked() {
        let current_session = session.get();
        spawn_local(async move {
            match cloud::portrait_signed_url(&current_session, &path).await {
                Ok(url) => portrait_url.set(Some(url)),
                Err(error) => save_status.set(format!("Não foi possível carregar o retrato: {}", error)),
            }
        });
    }
    if let Some(path) = own_critical_portrait_path.get_untracked() {
        let current_session = session.get();
        spawn_local(async move {
            match cloud::portrait_signed_url(&current_session, &path).await {
                Ok(url) => critical_portrait_url.set(Some(url)),
                Err(error) => save_status.set(format!("Não foi possível carregar o portrait crítico: {}", error)),
            }
        });
    }

    Effect::new(move |_| save_sheet(&sheet.get()));
    Effect::new(move |_| {
        if is_master {
            let mode = if master_mode.get() { "master" } else { "player" };
            if let Some(storage) = web_sys::window().and_then(|window| window.local_storage().ok().flatten()) {
                let _ = storage.set_item("samsara-interface-mode", mode);
            }
        }
    });

    let load_combat_cards = move || {
        combat_cards_loading.set(true);
        combat_cards_error.set(String::new());
        let current_session = session.get();
        spawn_local(async move {
            match cloud::list_combat_cards(&current_session).await {
                Ok(cards) => combat_cards.set(cards),
                Err(error) => combat_cards_error.set(error),
            }
            combat_cards_loading.set(false);
        });
    };
    let load_master_notes = move || {
        let current_session = session.get();
        spawn_local(async move {
            match cloud::load_master_notes(&current_session).await {
                Ok(notes) => {
                    if notes.is_empty() {
                        let fallback = web_sys::window().and_then(|w| w.local_storage().ok().flatten())
                            .and_then(|storage| storage.get_item("samsara-master-info-notes").ok().flatten())
                            .unwrap_or_default();
                        master_info_notes.set(fallback);
                    } else { master_info_notes.set(notes); }
                },
                Err(error) => combat_cards_error.set(error),
            }
        });
    };
    let save_master_workspace = move || {
        combat_cards_saving.set(true);
        combat_cards_error.set(String::new());
        let current_session = session.get();
        let notes = master_info_notes.get();
        let cards = combat_cards.get();
        spawn_local(async move {
            let result = async {
                cloud::save_master_notes(&current_session, &notes).await?;
                for (index, card) in cards.into_iter().enumerate() {
                    if card.id.is_empty() {
                        let created = cloud::create_combat_card(&current_session, &card).await?;
                        combat_cards.update(|items| {
                            if let Some(item) = items.get_mut(index) {
                                item.id = created.id.clone();
                            }
                        });
                    } else {
                        cloud::update_combat_card(&current_session, &card).await?;
                    }
                }
                Ok::<(), String>(())
            }.await;
            match result {
                Ok(()) => save_status.set("Informações e fichas de combate salvas no Supabase.".to_string()),
                Err(error) => combat_cards_error.set(error),
            }
            combat_cards_saving.set(false);
        });
    };

    let load_master_roster = move || {
        master_roster_revision.update(|revision| *revision = revision.wrapping_add(1));
        master_loading.set(true);
        master_error.set(String::new());
        let current_session = session.get();
        let library_signal = conditions_library.clone();
        let last_refreshed = conditions_last_refreshed;
        spawn_local(async move {
            let profiles_result = cloud::list_all_profiles(&current_session).await;
            match cloud::list_all_characters(&current_session).await {
                Ok(characters) => {
                    let mut loading_errors = Vec::new();
                    let profiles = match profiles_result {
                        Ok(profiles) => profiles,
                        Err(error) => {
                            loading_errors.push(format!("Não foi possível carregar os nomes das contas: {}", error));
                            Vec::new()
                        }
                    };
                    let universal_temperature = characters.first()
                        .and_then(|character| character.sheet_data.get("temperature"))
                        .and_then(serde_json::Value::as_i64)
                        .unwrap_or(20)
                        .clamp(-30, 50) as i32;
                    master_temperature.set(universal_temperature);

                    let mut characters = characters;
                    let mut temperature_updates = Vec::new();
                    for character in &mut characters {
                        let stored_temperature = character.sheet_data.get("temperature")
                            .and_then(serde_json::Value::as_i64)
                            .unwrap_or(20) as i32;
                        if stored_temperature != universal_temperature {
                            if let Some(object) = character.sheet_data.as_object_mut() {
                                object.insert("temperature".into(), serde_json::json!(universal_temperature));
                                temperature_updates.push(character.clone());
                            }
                        }
                    }
                    if !temperature_updates.is_empty() {
                        match update_master_characters_concurrently(&current_session, temperature_updates).await {
                            Ok(results) => {
                                for (character, result) in results {
                                    if let Err(error) = result {
                                        loading_errors.push(format!(
                                            "Não foi possível sincronizar a temperatura de {}: {}",
                                            character.name,
                                            error
                                        ));
                                    }
                                }
                            }
                            Err(error) => loading_errors.push(format!(
                                "Não foi possível sincronizar a temperatura universal: {}",
                                error
                            )),
                        }
                    }

                    let mut character_portrait_paths = Vec::with_capacity(characters.len());
                    for mut character in characters {
                        // Limpeza pontual: remove a condição antiga "cagada" da ficha Aniez.
                        let mut removed_old_condition = false;
                        if character.name.eq_ignore_ascii_case("aniez") {
                            if let Some(conditions) = character.sheet_data.get_mut("conditions").and_then(serde_json::Value::as_array_mut) {
                                let original_len = conditions.len();
                                conditions.retain(|condition| {
                                    !condition.get("name")
                                        .and_then(serde_json::Value::as_str)
                                        .map(|name| name.eq_ignore_ascii_case("cagada"))
                                        .unwrap_or(false)
                                });
                                removed_old_condition = conditions.len() != original_len;
                            }
                        }
                        if removed_old_condition {
                            if let Err(error) = cloud::update_character_as_master(
                                &current_session,
                                &character.id,
                                &character.name,
                                character.portrait_path.as_deref(),
                                character.sheet_data.clone(),
                            ).await {
                                loading_errors.push(format!(
                                    "A ficha Aniez foi carregada, mas não foi possível remover a condição antiga: {}",
                                    error
                                ));
                            }
                        }
                        let character_pv = character.sheet_data.get("pv")
                            .and_then(serde_json::Value::as_i64)
                            .unwrap_or(0);
                        let portrait_path = if character_pv > 0 {
                            character.portrait_path.as_deref()
                        } else {
                            character.sheet_data.get("critical_portrait_path")
                                .and_then(serde_json::Value::as_str)
                        };
                        let portrait_path = portrait_path.map(str::to_string);
                        character_portrait_paths.push((character, portrait_path));
                    }
                    let paths = character_portrait_paths.iter()
                        .filter_map(|(_, path)| path.clone())
                        .collect::<Vec<_>>();
                    let path_count = paths.len();
                    let mut portrait_results = match sign_portrait_paths_concurrently(
                        &current_session,
                        paths,
                    ).await {
                        Ok(results) => results.into_iter(),
                        Err(error) => {
                            loading_errors.push(format!("Não foi possível carregar os links de retrato: {}", error));
                            vec![Err(error); path_count].into_iter()
                        }
                    };
                    let mut cards = Vec::with_capacity(character_portrait_paths.len());
                    for (character, path) in character_portrait_paths {
                        let portrait = if path.is_some() {
                            match portrait_results.next() {
                                Some(Ok(url)) => Some(url),
                                Some(Err(error)) => {
                                    loading_errors.push(format!(
                                        "Não foi possível carregar o retrato de {}: {}",
                                        character.name,
                                        error
                                    ));
                                    None
                                }
                                None => {
                                    loading_errors.push(format!(
                                        "O link do retrato de {} não foi retornado.",
                                        character.name
                                    ));
                                    None
                                }
                            }
                        } else {
                            None
                        };
                        cards.push((character, portrait));
                    }
                    if !loading_errors.is_empty() {
                        master_error.set(format!(
                            "A lista foi carregada parcialmente: {}",
                            loading_errors.join(" ")
                        ));
                    }
                    let library = conditions_library_from_characters(
                        cards.iter().map(|(character, _)| character),
                    );
                    if library_signal.get_untracked() != library {
                        library_signal.set(library);
                    }
                    last_refreshed.set(js_sys::Date::now());
                    master_profiles.set(profiles);
                    master_characters.set(cards);
                }
                Err(error) => master_error.set(error),
            }
            master_loading.set(false);
        });
    };

    if initial_master_mode {
        load_master_roster();
    }

    let update_roster_survival = move |id: String, field: &'static str, value: String| {
        // Evita duas gravações concorrentes com versões diferentes da mesma ficha.
        if master_survival_saving.get_untracked()
            || master_advancing_time.get_untracked()
            || master_saving.get_untracked()
        {
            return;
        }

        let mut roster = master_characters.get_untracked();
        let Some(index) = roster.iter().position(|(character, _)| character.id == id) else { return; };
        let previous_value = roster[index].0.sheet_data.get(field).cloned();
        let mut target = roster[index].0.clone();
        target.sheet_data[field] = serde_json::Value::String(value);
        let target_id = target.id.clone();
        let target_name = target.name.clone();
        let target_portrait = target.portrait_path.clone();
        let data = target.sheet_data.clone();

        // Atualiza a tela imediatamente para que o botão Salvar nunca leia
        // o valor antigo enquanto a requisição ao Supabase ainda está em andamento.
        roster[index].0 = target;
        master_roster_revision.update(|revision| *revision = revision.wrapping_add(1));
        master_characters.set(roster);
        master_survival_saving.set(true);
        master_error.set(String::new());

        let auth_session = session.get_untracked();
        spawn_local(async move {
            let result = cloud::update_character_as_master(
                &auth_session, &target_id, &target_name, target_portrait.as_deref(), data
            ).await;

            match result {
                Ok(()) => master_error.set(String::new()),
                Err(error) => {
                    if let Some(previous_value) = previous_value {
                        master_characters.update(|items| {
                            if let Some(entry) = items.iter_mut().find(|(item, _)| item.id == target_id) {
                                entry.0.sheet_data[field] = previous_value;
                            }
                        });
                    }
                    master_error.set(format!("Não foi possível salvar o estado de sobrevivência: {}", error));
                }
            }
            master_survival_saving.set(false);
        });
    };

    let save_roster_temperature = move |value: i32| {
        master_temperature.set(value);
        if viewing_as_master.get_untracked() {
            sheet.update(|current_sheet| current_sheet.temperature = value);
        }
        let targets = master_characters.get_untracked().into_iter().map(|(mut character, portrait)| {
            if let Some(object) = character.sheet_data.as_object_mut() {
                object.insert("temperature".into(), serde_json::json!(value));
            }
            (character, portrait)
        }).collect::<Vec<_>>();
        master_roster_revision.update(|revision| *revision = revision.wrapping_add(1));
        master_characters.set(targets.clone());
        master_survival_saving.set(true);
        let auth_session = session.get_untracked();
        spawn_local(async move {
            let characters = targets.into_iter().map(|(character, _)| character).collect();
            match update_master_characters_concurrently(&auth_session, characters).await {
                Ok(results) => {
                    let failures = results.into_iter()
                        .filter_map(|(character, result)| result.err().map(|error| {
                            format!("{}: {}", character.name, error)
                        }))
                        .collect::<Vec<_>>();
                    if failures.is_empty() {
                        master_error.set(String::new());
                    } else {
                        master_error.set(format!(
                            "Não foi possível atualizar a temperatura de todas as fichas: {}",
                            failures.join("; ")
                        ));
                    }
                }
                Err(error) => master_error.set(format!(
                    "Não foi possível atualizar a temperatura de todas as fichas: {}",
                    error
                )),
            }
            master_survival_saving.set(false);
        });
    };

    let save_master_roster = move || {
        if master_saving.get_untracked() || master_loading.get_untracked()
            || master_advancing_time.get_untracked() || master_survival_saving.get_untracked()
        {
            return;
        }
        let targets = master_characters.get_untracked();
        if targets.is_empty() {
            master_error.set("Nenhuma ficha de jogador foi encontrada.".to_string());
            return;
        }

        master_saving.set(true);
        master_error.set(String::new());
        let auth_session = session.get_untracked();
        let saving_signal = master_saving;
        let error_signal = master_error;

        spawn_local(async move {
            let characters = targets.into_iter().map(|(character, _)| character).collect::<Vec<_>>();
            let total = characters.len();
            match update_master_characters_concurrently(&auth_session, characters).await {
                Ok(results) => {
                    let failures = results.into_iter()
                        .filter_map(|(character, result)| result.err().map(|error| {
                            format!("{}: {}", character.name, error)
                        }))
                        .collect::<Vec<_>>();
                    if failures.is_empty() {
                        error_signal.set(format!("{} ficha(s) salva(s) na nuvem.", total));
                    } else {
                        error_signal.set(format!(
                            "Não foi possível salvar todas as fichas: {}",
                            failures.join("; ")
                        ));
                    }
                }
                Err(error) => error_signal.set(format!(
                    "Não foi possível salvar todas as fichas: {}",
                    error
                )),
            }
            saving_signal.set(false);
        });
    };

    let advance_survival_day = move || {
        if master_advancing_time.get_untracked() || master_loading.get_untracked()
            || master_survival_saving.get_untracked() || master_saving.get_untracked()
        {
            return;
        }
        let targets = master_characters.get_untracked();
        if targets.is_empty() {
            master_error.set("Nenhuma ficha de jogador foi encontrada.".to_string());
            return;
        }

        master_advancing_time.set(true);
        master_error.set(String::new());
        let auth_session = session.get_untracked();
        let roster_signal = master_characters;
        let roster_revision_signal = master_roster_revision;
        let advancing_signal = master_advancing_time;
        let error_signal = master_error;

        spawn_local(async move {
            let characters = targets.into_iter().map(|(mut character, _)| {
                if let Some(object) = character.sheet_data.as_object_mut() {
                    let hunger = object.get("hunger_state")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("Normal")
                        .to_string();
                    let thirst = object.get("thirst_state")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("Normal")
                        .to_string();
                    object.insert(
                        "hunger_state".into(),
                        serde_json::Value::String(next_survival_stage(
                            &hunger, &["Cheio", "Normal", "Fome", "Desnutrição"]
                        )),
                    );
                    object.insert(
                        "thirst_state".into(),
                        serde_json::Value::String(next_survival_stage(
                            &thirst, &["Hidratado", "Normal", "Sede", "Desidratado"]
                        )),
                    );
                }
                character
            }).collect::<Vec<_>>();

            match update_master_characters_concurrently(&auth_session, characters).await {
                Ok(results) => {
                    let succeeded = results.iter().any(|(_, result)| result.is_ok());
                    if succeeded {
                        roster_signal.update(|items| {
                            for (updated, result) in &results {
                                if result.is_ok() {
                                    if let Some(entry) = items.iter_mut().find(|(item, _)| item.id == updated.id) {
                                        entry.0 = updated.clone();
                                    }
                                }
                            }
                        });
                        roster_revision_signal.update(|revision| *revision = revision.wrapping_add(1));
                    }
                    let failures = results.into_iter()
                        .filter_map(|(character, result)| result.err().map(|error| {
                            format!("{}: {}", character.name, error)
                        }))
                        .collect::<Vec<_>>();
                    if failures.is_empty() {
                        error_signal.set("Um dia se passou: fome e sede avançaram para todos os jogadores.".to_string());
                    } else {
                        error_signal.set(format!(
                            "O tempo avançou parcialmente. Não foi possível salvar: {}",
                            failures.join("; ")
                        ));
                    }
                }
                Err(error) => error_signal.set(format!(
                    "O tempo não pôde ser sincronizado: {}",
                    error
                )),
            }
            advancing_signal.set(false);
        });
    };

    let restore_own_sheet = move || {
        if viewing_as_master.get_untracked() {
            let restored_sheet = own_sheet.get_untracked();
            sheet.set(restored_sheet);
            character_id.set(own_character_id.get_untracked());
            portrait_url.set(None);
            critical_portrait_url.set(None);
            if let Some(path) = own_portrait_path.get_untracked() {
                let current_session = session.get();
                spawn_local(async move {
                    if let Ok(url) = cloud::portrait_signed_url(&current_session, &path).await {
                        portrait_url.set(Some(url));
                    }
                });
            }
            if let Some(path) = own_critical_portrait_path.get_untracked() {
                let current_session = session.get();
                spawn_local(async move {
                    if let Ok(url) = cloud::portrait_signed_url(&current_session, &path).await {
                        critical_portrait_url.set(Some(url));
                    }
                });
            }
        }
        viewing_as_master.set(false);
        viewing_master_owner_id.set(None);
    };

    let switch_player_character: Callback<cloud::CloudCharacter> = Callback::new({
        let sheet_signal = sheet.clone();
        let session_signal = session.clone();
        let character_id_signal = character_id.clone();
        let save_status_signal = save_status.clone();
        let saving_signal = saving.clone();
        let player_characters_signal = player_characters.clone();
        let master_characters_signal = master_characters.clone();
        let own_sheet_signal = own_sheet.clone();
        let own_character_id_signal = own_character_id.clone();
        let own_portrait_path_signal = own_portrait_path.clone();
        let own_critical_portrait_path_signal = own_critical_portrait_path.clone();
        let portrait_url_signal = portrait_url.clone();
        let critical_portrait_url_signal = critical_portrait_url.clone();
        let selected_theme_signal = selected_theme.clone();
        let resource_editing_signal = resource_editing.clone();
        let skill_form_open_signal = skill_form_open.clone();
        let tab_signal = tab.clone();

        move |target: cloud::CloudCharacter| {
            let current_id = character_id_signal.get_untracked();
            if target.id == current_id {
                tab_signal.set(0);
                return;
            }
            if saving_signal.get_untracked() {
                return;
            }
            let is_master_view = viewing_as_master.get_untracked();

            let current_sheet = sheet_signal.get_untracked();
            let current_data = match serde_json::to_value(&current_sheet) {
                Ok(data) => data,
                Err(error) => {
                    save_status_signal.set(format!("Não foi possível preparar a ficha atual: {}", error));
                    return;
                }
            };
            let current_name = current_sheet.name.clone();
            let current_portrait_url = portrait_url_signal.get_untracked();
            let current_session = session_signal.get_untracked();
            let user_id = current_session.user.id.clone();

            saving_signal.set(true);
            save_status_signal.set("Salvando a ficha atual antes da troca...".to_string());

            spawn_local(async move {
                let result = if is_master_view {
                    cloud::update_character_as_master(
                        &current_session,
                        &current_id,
                        &current_name,
                        current_sheet.portrait_path.as_deref(),
                        current_data.clone(),
                    ).await
                } else {
                    cloud::update_character(
                        &current_session,
                        &current_id,
                        &current_name,
                        current_sheet.portrait_path.as_deref(),
                        current_data.clone(),
                    ).await
                };

                match result {
                    Ok(()) => {
                        if is_master_view {
                            master_characters_signal.update(|items| {
                                if let Some((stored, thumbnail)) = items.iter_mut()
                                    .find(|(stored, _)| stored.id == current_id)
                                {
                                    stored.name = current_name.clone();
                                    stored.sheet_data = current_data.clone();
                                    stored.portrait_path = current_sheet.portrait_path.clone();
                                    *thumbnail = current_portrait_url.clone();
                                }
                            });
                        } else {
                            player_characters_signal.update(|items| {
                                if let Some((stored, thumbnail)) = items.iter_mut()
                                    .find(|(stored, _)| stored.id == current_id)
                                {
                                    stored.name = current_name.clone();
                                    stored.sheet_data = current_data.clone();
                                    stored.portrait_path = current_sheet.portrait_path.clone();
                                    *thumbnail = current_portrait_url.clone();
                                }
                            });
                        }

                        let mut loaded = serde_json::from_value::<Sheet>(target.sheet_data.clone())
                            .unwrap_or_default();
                        if loaded.conditions.is_empty() {
                            loaded.conditions = default_conditions();
                        }
                        if loaded.portrait_path.is_none() {
                            loaded.portrait_path = target.portrait_path.clone();
                        }
                        let normal_path = loaded.portrait_path.clone();
                        let critical_path = loaded.critical_portrait_path.clone();
                        let loaded_name = loaded.name.clone();

                        sheet_signal.set(loaded.clone());
                        character_id_signal.set(target.id.clone());
                        if !is_master_view {
                            own_sheet_signal.set(loaded);
                            own_character_id_signal.set(target.id.clone());
                            own_portrait_path_signal.set(normal_path.clone());
                            own_critical_portrait_path_signal.set(critical_path.clone());
                            save_active_character_id(&user_id, &target.id);
                        }

                        portrait_url_signal.set(None);
                        critical_portrait_url_signal.set(None);
                        if let Some(path) = normal_path {
                            let portrait_session = current_session.clone();
                            let portrait_signal = portrait_url_signal.clone();
                            spawn_local(async move {
                                if let Ok(url) = cloud::portrait_signed_url(&portrait_session, &path).await {
                                    portrait_signal.set(Some(url));
                                }
                            });
                        }
                        if let Some(path) = critical_path {
                            let portrait_session = current_session.clone();
                            let portrait_signal = critical_portrait_url_signal.clone();
                            spawn_local(async move {
                                if let Ok(url) = cloud::portrait_signed_url(&portrait_session, &path).await {
                                    portrait_signal.set(Some(url));
                                }
                            });
                        }

                        if !is_master_view {
                            selected_theme_signal.set(load_color_theme(&target.id));
                        }
                        resource_editing_signal.set(false);
                        skill_form_open_signal.set(false);
                        tab_signal.set(0);
                        save_status_signal.set(format!("Ficha \"{}\" selecionada.", loaded_name));
                    }
                    Err(error) => {
                        save_status_signal.set(format!("Não foi possível trocar de ficha porque a ficha atual não foi salva: {}", error));
                    }
                }
                saving_signal.set(false);
            });
        }
    });

    let create_player_character: Callback<()> = Callback::new({
        let sheet_signal = sheet.clone();
        let session_signal = session.clone();
        let character_id_signal = character_id.clone();
        let save_status_signal = save_status.clone();
        let saving_signal = saving.clone();
        let player_characters_signal = player_characters.clone();
        let own_sheet_signal = own_sheet.clone();
        let own_character_id_signal = own_character_id.clone();
        let own_portrait_path_signal = own_portrait_path.clone();
        let own_critical_portrait_path_signal = own_critical_portrait_path.clone();
        let portrait_url_signal = portrait_url.clone();
        let critical_portrait_url_signal = critical_portrait_url.clone();
        let selected_theme_signal = selected_theme.clone();
        let resource_editing_signal = resource_editing.clone();
        let skill_form_open_signal = skill_form_open.clone();
        let tab_signal = tab.clone();

        move |_| {
            if saving_signal.get_untracked() || viewing_as_master.get_untracked() {
                return;
            }

            let current_id = character_id_signal.get_untracked();
            let current_sheet = sheet_signal.get_untracked();
            let current_data = match serde_json::to_value(&current_sheet) {
                Ok(data) => data,
                Err(error) => {
                    save_status_signal.set(format!("Não foi possível preparar a ficha atual: {}", error));
                    return;
                }
            };
            let current_name = current_sheet.name.clone();
            let current_portrait_url = portrait_url_signal.get_untracked();
            let current_session = session_signal.get_untracked();
            let user_id = current_session.user.id.clone();
            let new_sheet = Sheet::default();
            let new_data = match serde_json::to_value(&new_sheet) {
                Ok(data) => data,
                Err(error) => {
                    save_status_signal.set(format!("Não foi possível preparar a nova ficha: {}", error));
                    return;
                }
            };

            saving_signal.set(true);
            save_status_signal.set("Salvando a ficha atual e criando outra...".to_string());

            spawn_local(async move {
                let save_result = cloud::update_character(
                    &current_session,
                    &current_id,
                    &current_name,
                    current_sheet.portrait_path.as_deref(),
                    current_data.clone(),
                ).await;

                match save_result {
                    Ok(()) => {
                        player_characters_signal.update(|items| {
                            if let Some((stored, thumbnail)) = items.iter_mut()
                                .find(|(stored, _)| stored.id == current_id)
                            {
                                stored.name = current_name.clone();
                                stored.sheet_data = current_data.clone();
                                stored.portrait_path = current_sheet.portrait_path.clone();
                                *thumbnail = current_portrait_url.clone();
                            }
                        });

                        match cloud::create_character(&current_session, &new_sheet.name, new_data).await {
                            Ok(created) => {
                                let new_id = created.id.clone();
                                player_characters_signal.update(|items| items.push((created, None)));
                                sheet_signal.set(new_sheet.clone());
                                character_id_signal.set(new_id.clone());
                                own_sheet_signal.set(new_sheet.clone());
                                own_character_id_signal.set(new_id.clone());
                                own_portrait_path_signal.set(None);
                                own_critical_portrait_path_signal.set(None);
                                save_active_character_id(&user_id, &new_id);

                                portrait_url_signal.set(None);
                                critical_portrait_url_signal.set(None);
                                selected_theme_signal.set(load_color_theme(&new_id));
                                resource_editing_signal.set(false);
                                skill_form_open_signal.set(false);
                                tab_signal.set(0);
                                save_status_signal.set("Nova ficha criada. Personalize o personagem e salve suas alterações.".to_string());
                            }
                            Err(error) => {
                                save_status_signal.set(format!("A ficha atual foi salva, mas não foi possível criar outra: {}", error));
                            }
                        }
                    }
                    Err(error) => {
                        save_status_signal.set(format!("Não foi possível criar outra ficha porque a ficha atual não foi salva: {}", error));
                    }
                }
                saving_signal.set(false);
            });
        }
    });

    // Os jogadores consultam o estado compartilhado periodicamente para receber o aviso.
    let poll_session = session.clone();
    let poll_character_id = character_id.clone();
    let poll_sheet = sheet.clone();
    let poll_master_mode = master_mode.clone();
    let poll_viewing_as_master = viewing_as_master.clone();
    let poll_popup = turn_popup_open.clone();
    let poll_key = turn_popup_key.clone();
    let poll_tab = tab.clone();
    let poll_conditions = conditions_library.clone();
    let poll_master_characters = master_characters.clone();
    let poll_master_roster_polling = master_roster_polling.clone();
    let poll_master_roster_revision = master_roster_revision.clone();
    let poll_master_loading = master_loading.clone();
    let poll_master_saving = master_saving.clone();
    let poll_master_advancing = master_advancing_time.clone();
    let poll_master_survival_saving = master_survival_saving.clone();
    let poll_is_master = is_master;
    let poll_conditions_busy = Rc::new(Cell::new(false));
    let poll_conditions_last_refreshed = conditions_last_refreshed;
    let poll_player_sheet_busy = Rc::new(Cell::new(false));
    let poll_player_combat_busy = Rc::new(Cell::new(false));
    let poll_callback = Closure::wrap(Box::new(move || {
        if poll_is_master {
            // Mantém os cartões do Painel do Mestre sincronizados com as fichas
            // que os jogadores estão usando em outros dispositivos.
            if poll_master_mode.get_untracked()
                && poll_tab.get_untracked() == 3
                && !poll_master_loading.get_untracked()
                && !poll_master_saving.get_untracked()
                && !poll_master_advancing.get_untracked()
                && !poll_master_survival_saving.get_untracked()
                && !poll_master_roster_polling.get_untracked()
            {
                poll_master_roster_polling.set(true);
                let current_session = poll_session.get_untracked();
                let roster_signal = poll_master_characters.clone();
                let polling_signal = poll_master_roster_polling.clone();
                let revision_signal = poll_master_roster_revision.clone();
                let busy_loading = poll_master_loading.clone();
                let busy_saving = poll_master_saving.clone();
                let busy_advancing = poll_master_advancing.clone();
                let busy_survival = poll_master_survival_saving.clone();
                let started_revision = revision_signal.get_untracked();

                spawn_local(async move {
                    if let Ok(latest_characters) = cloud::list_all_characters(&current_session).await {
                        let can_apply = revision_signal.get_untracked() == started_revision
                            && !busy_loading.get_untracked()
                            && !busy_saving.get_untracked()
                            && !busy_advancing.get_untracked()
                            && !busy_survival.get_untracked();

                        if can_apply {
                            let current = roster_signal.get_untracked();
                            let changed = current.iter().any(|(character, _)| {
                                latest_characters.iter()
                                    .find(|item| item.id == character.id)
                                    .is_some_and(|latest| {
                                        character.name != latest.name
                                            || character.sheet_data != latest.sheet_data
                                    })
                            });
                            if changed {
                                roster_signal.update(|current| {
                                    for (character, _) in current.iter_mut() {
                                        if let Some(latest) = latest_characters.iter()
                                            .find(|item| item.id == character.id)
                                        {
                                            if character.name != latest.name || character.sheet_data != latest.sheet_data {
                                                character.name = latest.name.clone();
                                                character.sheet_data = latest.sheet_data.clone();
                                            }
                                        }
                                    }
                                });
                            }
                        }
                    }
                    polling_signal.set(false);
                });
            }

            if poll_master_mode.get_untracked()
                && poll_tab.get_untracked() == 4
                && js_sys::Date::now() - poll_conditions_last_refreshed.get_untracked() >= 30_000.0
                && !poll_conditions_busy.replace(true)
            {
                let current_session = poll_session.get_untracked();
                let library_signal = poll_conditions.clone();
                let polling_signal = poll_conditions_busy.clone();
                let refreshed_at = poll_conditions_last_refreshed;
                refreshed_at.set(js_sys::Date::now());
                spawn_local(async move {
                    if let Ok(characters) = cloud::list_all_characters(&current_session).await {
                        let library = conditions_library_from_characters(&characters);
                        if library_signal.get_untracked() != library {
                            library_signal.set(library);
                        }
                        refreshed_at.set(js_sys::Date::now());
                    }
                    polling_signal.set(false);
                });
            }
            return;
        }
        if poll_master_mode.get_untracked() || poll_viewing_as_master.get_untracked() {
            return;
        }
        let current_session = poll_session.get_untracked();
        let current_character_id = poll_character_id.get_untracked();

        // As mudanças de sobrevivência feitas pelo Mestre também precisam chegar
        // às fichas que já estão abertas nos dispositivos dos jogadores.
        // Atualizamos somente estes campos, que são somente leitura para o jogador,
        // preservando quaisquer outras alterações locais ainda não salvas.
        let sheet_session = current_session.clone();
        let sheet_character_id = current_character_id.clone();
        let sheet_signal = poll_sheet.clone();
        if !poll_player_sheet_busy.replace(true) {
            let polling_signal = poll_player_sheet_busy.clone();
            spawn_local(async move {
                if let Ok(Some(latest_character)) = cloud::load_character_by_id(&sheet_session, &sheet_character_id).await {
                    if latest_character.id == sheet_character_id {
                        if let Ok(remote_sheet) = serde_json::from_value::<Sheet>(latest_character.sheet_data) {
                            let current_sheet = sheet_signal.get_untracked();
                            let changed = current_sheet.hunger_state != remote_sheet.hunger_state
                                || current_sheet.thirst_state != remote_sheet.thirst_state
                                || current_sheet.temperature != remote_sheet.temperature;
                            if changed {
                                sheet_signal.update(|current_sheet| {
                                    current_sheet.hunger_state = remote_sheet.hunger_state.clone();
                                    current_sheet.thirst_state = remote_sheet.thirst_state.clone();
                                    current_sheet.temperature = remote_sheet.temperature;
                                });
                            }
                        }
                    }
                }
                polling_signal.set(false);
            });
        }

        if !poll_player_combat_busy.replace(true) {
            let polling_signal = poll_player_combat_busy.clone();
            let popup = poll_popup.clone();
            let popup_key = poll_key.clone();
            let popup_participant = turn_popup_participant.clone();
            spawn_local(async move {
                match cloud::load_combat_state(&current_session).await {
                    Ok(Some(state)) if state.is_active => {
                        if let Some(current) = state.turn_order.get(state.current_index) {
                            if current.character_id == current_character_id {
                                let key = format!("{}:{}:{}", state.round, state.current_index, current.character_id);
                                if popup_participant.get_untracked().as_ref() != Some(current) {
                                    popup_participant.set(Some(current.clone()));
                                }
                                if popup_key.get_untracked() != key {
                                    popup_key.set(key);
                                    popup.set(true);
                                }
                            } else if popup.get_untracked() {
                                popup.set(false);
                            }
                        } else if popup.get_untracked() {
                            popup.set(false);
                        }
                    }
                    _ if popup.get_untracked() => popup.set(false),
                    _ => {}
                }
                polling_signal.set(false);
            });
        }
    }) as Box<dyn FnMut()>);
    let poll_window = web_sys::window();
    let poll_interval = poll_window.as_ref().and_then(|window| {
        window.set_interval_with_callback_and_timeout_and_arguments_0(
            poll_callback.as_ref().unchecked_ref(), 2500
        ).ok()
    });
    if let Some(interval) = poll_interval {
        on_cleanup(move || {
            if let Some(window) = web_sys::window() {
                window.clear_interval_with_handle(interval);
            }
        });
    }
    poll_callback.forget();

    let refresh_busy = Rc::new(Cell::new(false));
    let refresh_callback = Closure::wrap(Box::new(move || {
        if web_sys::window()
            .and_then(|window| window.document())
            .is_some_and(|document| document.hidden())
        {
            return;
        }
        if refresh_busy.replace(true) {
            return;
        }
        let session_signal = session;
        let status_signal = save_status;
        let busy_signal = refresh_busy.clone();
        spawn_local(async move {
            // Uma falha momentânea não encerra a sessão. Mantemos o token anterior
            // e tentamos novamente no próximo ciclo/retorno ao primeiro plano.
            match auth::refresh_session().await {
                Ok(refreshed_session) => session_signal.set(refreshed_session),
                Err(error) => status_signal.set(format!("A sessão será renovada novamente quando a conexão voltar: {}", error)),
            }
            busy_signal.set(false);
        });
    }) as Box<dyn FnMut()>);
    let refresh_window = web_sys::window();
    let refresh_interval = refresh_window.as_ref().and_then(|window| {
        window.set_interval_with_callback_and_timeout_and_arguments_0(
            refresh_callback.as_ref().unchecked_ref(),
            SESSION_REFRESH_INTERVAL_MS,
        ).ok()
    });
    let refresh_document = refresh_window.as_ref().and_then(|window| window.document());
    let refresh_listener_registered = refresh_document.as_ref().is_some_and(|document| {
        document
            .add_event_listener_with_callback(
                "visibilitychange",
                refresh_callback.as_ref().unchecked_ref(),
            )
            .is_ok()
    });

    if refresh_interval.is_some() || refresh_listener_registered {
        let document = refresh_document.clone();
        // Clone apenas a referência JS da função; ScopedClosure não implementa Clone.
        let callback_for_cleanup = refresh_callback
            .as_ref()
            .unchecked_ref::<js_sys::Function>()
            .clone();

        on_cleanup(move || {
            if let Some(interval) = refresh_interval {
                if let Some(window) = web_sys::window() {
                    window.clear_interval_with_handle(interval);
                }
            }

            if refresh_listener_registered {
                if let Some(document) = document {
                    let _ = document.remove_event_listener_with_callback(
                        "visibilitychange",
                        &callback_for_cleanup,
                    );
                }
            }
        });
        refresh_callback.forget();
    }


    let skill_items = move || load_skill_items(&sheet.get().abilities);

    let save_skill_items = move |items: Vec<SkillEntry>| {
        sheet.update(|s| {
            s.abilities = serde_json::to_string(&items).unwrap_or_default();
        });
    };

    let add_skill = move |_| {
        let name = skill_name.get().trim().to_string();
        let description = skill_description.get().trim().to_string();

        if name.is_empty() {
            return;
        }

        let mut items = skill_items();
        if !items.iter().any(|item| item.name.eq_ignore_ascii_case(&name)) {
            items.push(SkillEntry {
                name,
                description,
                children: Vec::new(),
            });
        }
        save_skill_items(items);
        skill_name.set(String::new());
        skill_description.set(String::new());
    };

    let remove_skill = move |skill_to_remove: String| {
        let mut items = skill_items();
        remove_skill_entry(&mut items, &skill_to_remove);
        save_skill_items(items);
    };

    let update_skill_drop_position = move |target_name: String, ev: &web_sys::DragEvent| {
        if !skill_reordering.get() {
            return;
        }
        let source_name = skill_drag_source.get_untracked().unwrap_or_default();
        if source_name.is_empty() || source_name == target_name {
            skill_drop_position.set(None);
            return;
        }
        let Some(element) = ev.current_target()
            .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
        else {
            skill_drop_position.set(None);
            return;
        };

        let preview = match skill_drop_zone(&element, f64::from(ev.client_y())) {
            SkillDropZone::Before => SkillDropPreview::Before(target_name),
            SkillDropZone::After => SkillDropPreview::After(target_name),
            SkillDropZone::Merge => SkillDropPreview::Merge(target_name),
        };
        skill_drop_position.set(Some(preview));
    };

    // No espaço vazio da lista, mostra apenas a posição de inserção.
    let update_skill_drop_position_in_gap = move |ev: web_sys::DragEvent| {
        if !skill_reordering.get() || !skill_list_is_drop_gap_target(&ev) {
            return;
        }
        ev.prevent_default();
        let Some(list) = ev.current_target()
            .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
        else {
            return;
        };

        let source_name = skill_drag_source.get_untracked().unwrap_or_default();
        let preview = skill_drop_position_from_list(&list, ev.client_y()).filter(|target| {
            match target {
                SkillDropPreview::Before(name)
                | SkillDropPreview::After(name)
                | SkillDropPreview::Merge(name) => !source_name.is_empty() && name != &source_name,
                SkillDropPreview::Split(previous, next) => {
                    !source_name.is_empty()
                        && previous != &source_name
                        && next != &source_name
                }
            }
        });
        skill_drop_position.set(preview);
    };

    // O drop no gap só aceita alvos de inserção; mesclagem acontece sobre um cartão.
    let drop_skill_between = move |ev: web_sys::DragEvent| {
        if !skill_reordering.get_untracked() || !skill_list_is_drop_gap_target(&ev) {
            return;
        }
        ev.prevent_default();
        let payload = ev.data_transfer()
            .and_then(|data| data.get_data("text/plain").ok())
            .unwrap_or_default();

        if !payload.is_empty() {
            let insertion = match skill_drop_position.get_untracked() {
                Some(SkillDropPreview::Before(name)) => Some((name, false)),
                Some(SkillDropPreview::After(name)) => Some((name, true)),
                Some(SkillDropPreview::Split(_, next)) => Some((next, false)),
                _ => None,
            };
            if let Some((target_name, after)) = insertion {
                let mut items = skill_items();
                if reorder_skill_entry(&mut items, &payload, &target_name, after) {
                    save_skill_items(items);
                }
            }
        }
        skill_drop_position.set(None);
        skill_drag_source.set(None);
    };

    let drop_skill_on = move |target_name: String, ev: web_sys::DragEvent| {
        ev.prevent_default();
        let payload = ev.data_transfer()
            .and_then(|data| data.get_data("text/plain").ok())
            .unwrap_or_default();

        if payload.is_empty() || payload == target_name {
            skill_drop_position.set(None);
            skill_drag_source.set(None);
            return;
        }

        if !skill_reordering.get_untracked() {
            skill_drop_position.set(None);
            skill_drag_source.set(None);
            return;
        }

        let zone = ev.current_target()
            .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
            .map(|element| skill_drop_zone(&element, f64::from(ev.client_y())));

        match zone {
            Some(SkillDropZone::Before) => {
                let mut items = skill_items();
                if reorder_skill_entry(&mut items, &payload, &target_name, false) {
                    save_skill_items(items);
                }
            }
            Some(SkillDropZone::After) => {
                let mut items = skill_items();
                if reorder_skill_entry(&mut items, &payload, &target_name, true) {
                    save_skill_items(items);
                }
            }
            Some(SkillDropZone::Merge) => {
                let mut items = skill_items();
                if merge_skill_entries(&mut items, &payload, &target_name) {
                    let folder_name = items.iter()
                        .find(|item| (item.name == target_name && item.children.iter().any(|child| child.name == payload))
                            || (item.children.iter().any(|child| child.name == payload)
                                && item.children.iter().any(|child| child.name == target_name)))
                        .map(|item| item.name.clone());
                    save_skill_items(items);
                    if let Some(folder_name) = folder_name {
                        expanded_skill_folders.update(|expanded| {
                            if !expanded.contains(&folder_name) {
                                expanded.push(folder_name);
                            }
                        });
                    }
                }
            }
            None => {}
        }

        skill_drop_position.set(None);
        skill_drag_source.set(None);
    };

    let drop_skill_outside_folder = move |ev: web_sys::DragEvent| {
        ev.prevent_default();
        let payload = ev.data_transfer()
            .and_then(|data| data.get_data("text/plain").ok())
            .unwrap_or_default();
        let Ok((kind, folder_name, child_name)) =
            serde_json::from_str::<(String, String, String)>(&payload)
        else {
            return;
        };
        if kind != "samsara-folder-child" {
            return;
        }

        let mut items = skill_items();
        if detach_skill_entry(&mut items, &folder_name, &child_name) {
            save_skill_items(items);
            editing_skills.update(|names| names.retain(|name| name != &child_name));
        }
    };

    let start_skill_touch = move |payload: String, ev: web_sys::TouchEvent| {
        let coarse = web_sys::window()
            .and_then(|window| window.match_media("(pointer: coarse)").ok().flatten())
            .map(|media| media.matches())
            .unwrap_or(false);
        if !coarse { return; }
        if let Some(touch) = ev.touches().item(0) {
            touch_skill_candidate.set(Some((
                payload,
                js_sys::Date::now(),
                f64::from(touch.client_x()),
                f64::from(touch.client_y()),
            )));
            touch_skill_active.set(false);
        }
    };

    let move_skill_touch = move |ev: web_sys::TouchEvent| {
        let Some((payload, started, start_x, start_y)) = touch_skill_candidate.get_untracked() else {
            return;
        };
        let Some(touch) = ev.touches().item(0) else { return; };
        let x = f64::from(touch.client_x());
        let y = f64::from(touch.client_y());
        let elapsed = js_sys::Date::now() - started;
        let distance = ((x - start_x).powi(2) + (y - start_y).powi(2)).sqrt();
        if elapsed < 420.0 {
            if distance > 12.0 {
                touch_skill_candidate.set(None);
            }
            return;
        }

        ev.prevent_default();
        touch_skill_active.set(true);
        skill_dragging.set(true);

        let is_folder_child = serde_json::from_str::<(String, String, String)>(&payload)
            .map(|(kind, _, _)| kind == "samsara-folder-child")
            .unwrap_or(false);
        skill_reordering.set(!is_folder_child);
        if is_folder_child {
            skill_drop_position.set(None);
            return;
        }

        let Some(document) = web_sys::window().and_then(|window| window.document()) else {
            skill_drop_position.set(None);
            return;
        };
        let Some(target) = document.element_from_point(x as f32, y as f32) else {
            skill_drop_position.set(None);
            return;
        };

        if let Ok(Some(card)) = target.closest(".skill-entry, .skill-folder") {
            let name = card.get_attribute("data-skill-name").unwrap_or_default();
            if name.is_empty() || name == payload {
                skill_drop_position.set(None);
            } else {
                let preview = match skill_drop_zone(&card, y) {
                    SkillDropZone::Before => SkillDropPreview::Before(name),
                    SkillDropZone::After => SkillDropPreview::After(name),
                    SkillDropZone::Merge => SkillDropPreview::Merge(name),
                };
                skill_drop_position.set(Some(preview));
            }
        } else if let Ok(Some(list)) = target.closest(".skill-item-list") {
            let preview = skill_drop_position_from_list(&list, y as i32).filter(|target| {
                match target {
                    SkillDropPreview::Before(name)
                    | SkillDropPreview::After(name)
                    | SkillDropPreview::Merge(name) => name != &payload,
                    SkillDropPreview::Split(previous, next) => {
                        previous != &payload && next != &payload
                    }
                }
            });
            skill_drop_position.set(preview);
        } else {
            skill_drop_position.set(None);
        }
    };

    let end_skill_touch = move |ev: web_sys::TouchEvent| {
        if !touch_skill_active.get_untracked() {
            touch_skill_candidate.set(None);
            return;
        }
        ev.prevent_default();
        if let (Some((payload, _, _, _)), Some(touch)) =
            (touch_skill_candidate.get_untracked(), ev.changed_touches().item(0))
        {
            let x = f64::from(touch.client_x());
            let y = f64::from(touch.client_y());
            if let Some(document) = web_sys::window().and_then(|window| window.document()) {
                if let Some(target) = document.element_from_point(x as f32, y as f32) {
                    let child_payload = serde_json::from_str::<(String, String, String)>(&payload).ok();
                    if let Some((kind, source_folder, child_name)) = child_payload {
                        if kind == "samsara-folder-child" {
                            let target_folder = target.closest(".skill-folder").ok().flatten()
                                .and_then(|folder| folder.get_attribute("data-skill-name"));
                            if target_folder.as_deref() != Some(source_folder.as_str()) {
                                let mut items = skill_items();
                                if detach_skill_entry(&mut items, &source_folder, &child_name) {
                                    save_skill_items(items);
                                    editing_skills.update(|names| names.retain(|name| name != &child_name));
                                }
                            }
                        }
                    } else if let Ok(Some(card)) = target.closest(".skill-entry, .skill-folder") {
                        let target_name = card.get_attribute("data-skill-name").unwrap_or_default();
                        if !target_name.is_empty() && payload != target_name {
                            match skill_drop_zone(&card, y) {
                                SkillDropZone::Before => {
                                    let mut items = skill_items();
                                    if reorder_skill_entry(&mut items, &payload, &target_name, false) {
                                        save_skill_items(items);
                                    }
                                }
                                SkillDropZone::After => {
                                    let mut items = skill_items();
                                    if reorder_skill_entry(&mut items, &payload, &target_name, true) {
                                        save_skill_items(items);
                                    }
                                }
                                SkillDropZone::Merge => {
                                    let mut items = skill_items();
                                    if merge_skill_entries(&mut items, &payload, &target_name) {
                                        let folder_name = items.iter()
                                            .find(|item| (item.name == target_name && item.children.iter().any(|child| child.name == payload))
                                                || (item.children.iter().any(|child| child.name == payload)
                                                    && item.children.iter().any(|child| child.name == target_name)))
                                            .map(|item| item.name.clone());
                                        save_skill_items(items);
                                        if let Some(folder_name) = folder_name {
                                            expanded_skill_folders.update(|expanded| {
                                                if !expanded.contains(&folder_name) { expanded.push(folder_name); }
                                            });
                                        }
                                    }
                                }
                            }
                        }
                    } else if let Ok(Some(list)) = target.closest(".skill-item-list") {
                        let insertion = skill_drop_position_from_list(&list, y as i32);
                        let target = match insertion {
                            Some(SkillDropPreview::Before(name)) => Some((name, false)),
                            Some(SkillDropPreview::After(name)) => Some((name, true)),
                            Some(SkillDropPreview::Split(_, next)) => Some((next, false)),
                            _ => None,
                        };
                        if let Some((target_name, after)) = target {
                            let mut items = skill_items();
                            if reorder_skill_entry(&mut items, &payload, &target_name, after) {
                                save_skill_items(items);
                            }
                        }
                    }
                }
            }
        }
        touch_skill_candidate.set(None);
        touch_skill_active.set(false);
        skill_dragging.set(false);
        skill_reordering.set(false);
        skill_drop_position.set(None);
        skill_drag_source.set(None);
    };

    let submit_skill = move |_| {
        if !skill_form_open.get() {
            skill_form_open.set(true);
            return;
        }

        let has_name = !skill_name.get().trim().is_empty();
        if has_name {
            add_skill(());
            skill_form_open.set(false);
        }
    };

    let render_skill_list = move || {
        let items = skill_items();

        if items.is_empty() {
            view! {
                <p class="skill-empty">"Nenhuma habilidade adicionada."</p>
            }
            .into_any()
        } else {
            view! {
                <div
                    class="item-list skill-item-list"
                    on:dragover=move |ev: web_sys::DragEvent| update_skill_drop_position_in_gap(ev)
                    on:drop=move |ev: web_sys::DragEvent| drop_skill_between(ev)
                >
                    {items.into_iter().map(|entry| {
                        let entry_name = entry.name.clone();
                        let entry_name_for_drag = entry.name.clone();
                        let entry_name_for_dragover = entry.name.clone();
                        let entry_name_for_drop = entry.name.clone();
                        let entry_name_for_indicator_before = entry.name.clone();
                        let entry_name_for_indicator_after = entry.name.clone();
                        let entry_name_for_indicator_merge = entry.name.clone();
                        let entry_name_for_split_up = entry.name.clone();
                        let entry_name_for_split_down = entry.name.clone();
                        let entry_name_for_remove = entry.name.clone();
                        let entry_name_for_edit = entry.name.clone();
                        let entry_name_for_save = entry.name.clone();
                        let entry_name_for_description = entry.name.clone();
                        let is_editing = editing_skills.get().contains(&entry.name);

                        if entry.children.is_empty() {
                            let description = if entry.description.is_empty() {
                                "Nenhuma descrição registrada.".to_string()
                            } else {
                                entry.description.clone()
                            };
                            view! {
                                <div
                                    class="item skill-entry"
                                    attr:data-skill-name=entry_name.clone()
                                    draggable="true"
                                    on:touchstart={
                                        let start = start_skill_touch.clone();
                                        let payload = entry_name_for_drag.clone();
                                        move |ev: web_sys::TouchEvent| start(payload.clone(), ev)
                                    }
                                    on:touchmove=move |ev: web_sys::TouchEvent| move_skill_touch(ev)
                                    on:touchend=move |ev: web_sys::TouchEvent| end_skill_touch(ev)
                                    on:touchcancel=move |_| {
                                        touch_skill_candidate.set(None);
                                        touch_skill_active.set(false);
                                        skill_dragging.set(false);
                                        skill_reordering.set(false);
                                        skill_drop_position.set(None);
                                        skill_drag_source.set(None);
                                    }
                                    class:skill-drop-before=move || matches!(skill_drop_position.get().as_ref(), Some(SkillDropPreview::Before(name)) if name == &entry_name_for_indicator_before)
                                    class:skill-drop-after=move || matches!(skill_drop_position.get().as_ref(), Some(SkillDropPreview::After(name)) if name == &entry_name_for_indicator_after)
                                    class:skill-drop-merge=move || matches!(skill_drop_position.get().as_ref(), Some(SkillDropPreview::Merge(name)) if name == &entry_name_for_indicator_merge)
                                    class:skill-drop-split-up=move || matches!(skill_drop_position.get().as_ref(), Some(SkillDropPreview::Split(previous, _)) if previous == &entry_name_for_split_up)
                                    class:skill-drop-split-down=move || matches!(skill_drop_position.get().as_ref(), Some(SkillDropPreview::Split(_, next)) if next == &entry_name_for_split_down)
                                    on:dragstart=move |ev: web_sys::DragEvent| {
                                        if let Some(data) = ev.data_transfer() {
                                            let _ = data.set_data("text/plain", &entry_name_for_drag);
                                            data.set_effect_allowed("move");
                                            skill_drag_source.set(Some(entry_name_for_drag.clone()));
                                            skill_reordering.set(true);
                                        }
                                    }
                                    on:dragend=move |_| {
                                        skill_reordering.set(false);
                                        skill_drop_position.set(None);
                                        skill_drag_source.set(None);
                                    }
                                    on:dragover=move |ev: web_sys::DragEvent| {
                                        ev.prevent_default();
                                        update_skill_drop_position(entry_name_for_dragover.clone(), &ev);
                                    }
                                    on:drop=move |ev: web_sys::DragEvent| drop_skill_on(entry_name_for_drop.clone(), ev)
                                >
                                    <div class="item-title skill-entry-heading">
                                        {if is_editing {
                                            view! {
                                                <input
                                                    class="skill-edit-name"
                                                    aria-label="Nome da habilidade"
                                                    prop:value=entry_name.clone()
                                                    on:change=move |ev| {
                                                        let new_name = event_target_value(&ev).trim().to_string();
                                                        if new_name.is_empty() { return; }
                                                        let mut current = skill_items();
                                                        if let Some(skill) = current.iter_mut().find(|item| item.name == entry_name_for_save) {
                                                            skill.name = new_name.clone();
                                                            save_skill_items(current);
                                                            editing_skills.update(|names| {
                                                                if let Some(n) = names.iter_mut().find(|n| *n == &entry_name_for_save) {
                                                                    *n = new_name;
                                                                }
                                                            });
                                                        }
                                                    }
                                                />
                                            }.into_any()
                                        } else {
                                            view! { <strong>{entry.name.clone()}</strong> }.into_any()
                                        }}
                                        <div class="skill-entry-actions">
                                            <button
                                                type="button"
                                                class="inventory-icon-button inventory-delete-icon skill-remove-icon"
                                                aria-label="Remover habilidade"
                                                title="Remover habilidade"
                                                on:click=move |_| remove_skill(entry_name_for_remove.clone())
                                            >
                                                <svg viewBox="0 0 24 24" width="17" height="17" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                                                    <path d="M3 6h18"/>
                                                    <path d="M8 6V4h8v2"/>
                                                    <path d="m19 6-1 14H6L5 6"/>
                                                    <path d="M10 11v5M14 11v5"/>
                                                </svg>
                                            </button>
                                            <button
                                                type="button"
                                                class="skill-edit-button"
                                                on:click=move |_| editing_skills.update(|names| {
                                                    if let Some(index) = names.iter().position(|name| name == &entry_name_for_edit) {
                                                        names.remove(index);
                                                    } else {
                                                        names.push(entry_name_for_edit.clone());
                                                    }
                                                })
                                            >
                                                {if is_editing {
                                                    view! {
                                                        <svg viewBox="0 0 24 24" width="17" height="17" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                                                            <path d="m5 12 4 4L19 6"/>
                                                        </svg>
                                                    }.into_any()
                                                } else {
                                                    view! {
                                                        <svg viewBox="0 0 24 24" width="17" height="17" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                                                            <path d="M12 20h9"/>
                                                            <path d="M16.5 3.5a2.12 2.12 0 0 1 3 3L8 18l-4 1 1-4Z"/>
                                                        </svg>
                                                    }.into_any()
                                                }}
                                            </button>
                                        </div>
                                    </div>
                                    {if is_editing {
                                        view! {
                                            <textarea
                                                class="skill-edit-description"
                                                rows="2"
                                                aria-label="Descrição da habilidade"
                                                prop:value=entry.description.clone()
                                                on:change=move |ev| {
                                                    let value = event_target_value(&ev);
                                                    let mut current = skill_items();
                                                    if let Some(skill) = current.iter_mut().find(|item| item.name == entry_name_for_description) {
                                                        skill.description = value;
                                                        save_skill_items(current);
                                                    }
                                                }
                                            ></textarea>
                                        }.into_any()
                                    } else {
                                        view! { <p>{description}</p> }.into_any()
                                    }}
                                </div>
                            }.into_any()
                        } else {
                            let folder_name_for_toggle = entry.name.clone();
                            let folder_name_for_dragover = entry.name.clone();
                            let folder_name_for_drop = entry.name.clone();
                            let folder_name_for_drag = entry.name.clone();
                            let folder_name_for_indicator_before = entry.name.clone();
                            let folder_name_for_indicator_after = entry.name.clone();
                            let folder_name_for_indicator_merge = entry.name.clone();
                            let folder_name_for_split_up = entry.name.clone();
                            let folder_name_for_split_down = entry.name.clone();
                            let folder_name_for_description = entry.name.clone();
                            let folder_name_for_rename = entry.name.clone();
                            let folder_name_for_remove = entry.name.clone();
                            let is_expanded = expanded_skill_folders.get().contains(&entry.name);
                            let folder_description = entry.description.clone();
                            let folder_name = entry.name.clone();
                            let children = entry.children.clone();
                            view! {
                                <div
                                    class="item skill-folder"
                                    attr:data-skill-name=folder_name.clone()
                                    draggable=(!is_expanded).to_string()
                                    on:touchstart={
                                        let start = start_skill_touch.clone();
                                        let payload = folder_name_for_drag.clone();
                                        move |ev: web_sys::TouchEvent| {
                                            if !is_expanded { start(payload.clone(), ev); }
                                        }
                                    }
                                    on:touchmove=move |ev: web_sys::TouchEvent| {
                                        if !is_expanded { move_skill_touch(ev); }
                                    }
                                    on:touchend=move |ev: web_sys::TouchEvent| {
                                        if !is_expanded { end_skill_touch(ev); }
                                    }
                                    on:touchcancel=move |_| {
                                        touch_skill_candidate.set(None);
                                        touch_skill_active.set(false);
                                        skill_reordering.set(false);
                                        skill_drop_position.set(None);
                                        skill_drag_source.set(None);
                                    }
                                    class:skill-drop-before=move || matches!(skill_drop_position.get().as_ref(), Some(SkillDropPreview::Before(name)) if name == &folder_name_for_indicator_before)
                                    class:skill-drop-after=move || matches!(skill_drop_position.get().as_ref(), Some(SkillDropPreview::After(name)) if name == &folder_name_for_indicator_after)
                                    class:skill-drop-merge=move || matches!(skill_drop_position.get().as_ref(), Some(SkillDropPreview::Merge(name)) if name == &folder_name_for_indicator_merge)
                                    class:skill-drop-split-up=move || matches!(skill_drop_position.get().as_ref(), Some(SkillDropPreview::Split(previous, _)) if previous == &folder_name_for_split_up)
                                    class:skill-drop-split-down=move || matches!(skill_drop_position.get().as_ref(), Some(SkillDropPreview::Split(_, next)) if next == &folder_name_for_split_down)
                                    on:dragstart=move |ev: web_sys::DragEvent| {
                                        if !is_expanded {
                                            if let Some(data) = ev.data_transfer() {
                                                let _ = data.set_data("text/plain", &folder_name_for_drag);
                                                data.set_effect_allowed("move");
                                                skill_drag_source.set(Some(folder_name_for_drag.clone()));
                                                skill_reordering.set(true);
                                            }
                                        }
                                    }
                                    on:dragend=move |_| {
                                        skill_reordering.set(false);
                                        skill_drop_position.set(None);
                                        skill_drag_source.set(None);
                                    }
                                    on:dragover=move |ev: web_sys::DragEvent| {
                                        ev.prevent_default();
                                        update_skill_drop_position(folder_name_for_dragover.clone(), &ev);
                                    }
                                    on:drop=move |ev: web_sys::DragEvent| {
                                        ev.stop_propagation();
                                        drop_skill_on(folder_name_for_drop.clone(), ev);
                                    }
                                >
                                    <div class="item-title skill-folder-heading">
                                        {if is_expanded {
                                            view! {
                                                <input
                                                    class="skill-folder-name"
                                                    aria-label="Nome da pasta"
                                                    prop:value=folder_name.clone()
                                                    on:change=move |ev| {
                                                        let new_name = event_target_value(&ev).trim().to_string();
                                                        if new_name.is_empty() { return; }
                                                        let mut current = skill_items();
                                                        if current.iter().any(|item| item.name == new_name && item.name != folder_name_for_rename) {
                                                            return;
                                                        }
                                                        if let Some(folder) = current.iter_mut().find(|item| item.name == folder_name_for_rename) {
                                                            folder.name = new_name.clone();
                                                            save_skill_items(current);
                                                            expanded_skill_folders.update(|expanded| {
                                                                for name in expanded.iter_mut() {
                                                                    if name == &folder_name_for_rename {
                                                                        *name = new_name.clone();
                                                                    }
                                                                }
                                                            });
                                                            editing_skills.update(|names| {
                                                                for name in names.iter_mut() {
                                                                    if name == &folder_name_for_rename {
                                                                        *name = new_name.clone();
                                                                    }
                                                                }
                                                            });
                                                        }
                                                    }
                                                />
                                            }.into_any()
                                        } else {
                                            view! { <strong>{folder_name.clone()}</strong> }.into_any()
                                        }}
                                        <div class="skill-folder-actions">
                                            <button
                                                type="button"
                                                class="inventory-icon-button inventory-delete-icon skill-remove-icon"
                                                aria-label="Remover habilidade"
                                                title="Remover habilidade"
                                                on:click=move |_| remove_skill(folder_name_for_remove.clone())
                                            >
                                                <svg viewBox="0 0 24 24" width="17" height="17" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                                                    <path d="M3 6h18"/>
                                                    <path d="M8 6V4h8v2"/>
                                                    <path d="m19 6-1 14H6L5 6"/>
                                                    <path d="M10 11v5M14 11v5"/>
                                                </svg>
                                            </button>
                                            <button
                                                type="button"
                                                class="skill-folder-toggle"
                                                aria-label="Expandir ou recolher pasta"
                                                on:click=move |_| {
                                                    expanded_skill_folders.update(|expanded| {
                                                        if let Some(index) = expanded.iter().position(|name| name == &folder_name_for_toggle) {
                                                            expanded.remove(index);
                                                        } else {
                                                            expanded.push(folder_name_for_toggle.clone());
                                                        }
                                                    });
                                                    editing_skills.update(|names| names.retain(|name| name != &folder_name_for_toggle));
                                                }
                                            >
                                                {if is_expanded {
                                                    view! {
                                                        <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                                                            <path d="m6 9 6 6 6-6"/>
                                                        </svg>
                                                    }.into_any()
                                                } else {
                                                    view! {
                                                        <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                                                            <path d="m9 6 6 6-6 6"/>
                                                        </svg>
                                                    }.into_any()
                                                }}
                                            </button>
                                        </div>
                                    </div>
                                    {if is_expanded {
                                        view! {
                                            <div class="skill-folder-details">
                                                {
                                                    view! {
                                                        <textarea
                                                            class="skill-folder-description"
                                                            rows="2"
                                                            placeholder="Descrição da pasta..."
                                                            aria-label="Descrição da pasta"
                                                            prop:value=folder_description.clone()
                                                            on:change={
                                                                move |ev| {
                                                                let value = event_target_value(&ev);
                                                                let mut current = skill_items();
                                                                if let Some(folder) = current.iter_mut().find(|item| item.name == folder_name_for_description) {
                                                                    folder.description = value;
                                                                    save_skill_items(current);
                                                                }
                                                            }}
                                                        ></textarea>
                                                    }.into_any()
                                                }
                                                <div class="skill-folder-contents">
                                                    {children.into_iter().map(|child| {
                                                        let child_name = child.name.clone();
                                                        let child_name_for_remove = child.name.clone();
                                                        let child_name_for_edit = child.name.clone();
                                                        let child_name_for_save = child.name.clone();
                                                        let child_name_for_description = child.name.clone();
                                                        let child_description = if child.description.is_empty() {
                                                            "Nenhuma descrição registrada.".to_string()
                                                        } else {
                                                            child.description.clone()
                                                        };
                                                        let child_editing = editing_skills.get().contains(&child.name);
                                                        let child_drag_folder = folder_name.clone();
                                                        let child_drag_name = child.name.clone();
                                                        view! {
                                                            <div
                                                                class="skill-folder-child"
                                                                draggable="true"
                                                                on:touchstart={
                                                                    let start = start_skill_touch.clone();
                                                                    let payload = serde_json::to_string(&(
                                                                        "samsara-folder-child",
                                                                        child_drag_folder.clone(),
                                                                        child_drag_name.clone(),
                                                                    )).unwrap_or_default();
                                                                    move |ev: web_sys::TouchEvent| start(payload.clone(), ev)
                                                                }
                                                                on:touchmove=move |ev: web_sys::TouchEvent| move_skill_touch(ev)
                                                                on:touchend=move |ev: web_sys::TouchEvent| end_skill_touch(ev)
                                                                on:touchcancel=move |_| {
                                                                    touch_skill_candidate.set(None);
                                                                    touch_skill_active.set(false);
                                                                    skill_reordering.set(false);
                                                                    skill_drop_position.set(None);
                                                                }
                                                                on:dragstart=move |ev: web_sys::DragEvent| {
                                                                    skill_dragging.set(true);
                                                                    skill_reordering.set(false);
                                                                    if let Some(data) = ev.data_transfer() {
                                                                        let payload = serde_json::to_string(&(
                                                                            "samsara-folder-child",
                                                                            child_drag_folder.clone(),
                                                                            child_drag_name.clone(),
                                                                        )).unwrap_or_default();
                                                                        let _ = data.set_data("text/plain", &payload);
                                                                        data.set_effect_allowed("move");
                                                                    }
                                                                }
                                                                on:dragend=move |_| {
                                                                    skill_dragging.set(false);
                                                                    skill_reordering.set(false);
                                                                    skill_drop_position.set(None);
                                                                }
                                                            >
                                                                <div class="item-title skill-entry-heading">
                                                                    {if child_editing {
                                                                        view! {
                                                                            <input
                                                                                class="skill-edit-name"
                                                                                aria-label="Nome da habilidade"
                                                                                prop:value=child_name.clone()
                                                                                on:change=move |ev| {
                                                                                    let new_name = event_target_value(&ev).trim().to_string();
                                                                                    if new_name.is_empty() { return; }
                                                                                    let mut current = skill_items();
                                                                                    if let Some(folder) = current.iter_mut().find(|item| item.children.iter().any(|child| child.name == child_name_for_save)) {
                                                                                        if let Some(skill) = folder.children.iter_mut().find(|child| child.name == child_name_for_save) {
                                                                                            skill.name = new_name.clone();
                                                                                            save_skill_items(current);
                                                                                            editing_skills.update(|names| {
                                                                                                if let Some(name) = names.iter_mut().find(|name| *name == &child_name_for_save) {
                                                                                                    *name = new_name;
                                                                                                }
                                                                                            });
                                                                                        }
                                                                                    }
                                                                                }
                                                                            />
                                                                        }.into_any()
                                                                    } else {
                                                                        view! { <strong>{child.name.clone()}</strong> }.into_any()
                                                                    }}
                                                                    <div class="skill-entry-actions">
                                                                        <button
                                                type="button"
                                                class="inventory-icon-button inventory-delete-icon skill-remove-icon"
                                                aria-label="Remover habilidade"
                                                title="Remover habilidade"
                                                on:click=move |_| remove_skill(child_name_for_remove.clone())
                                            >
                                                <svg viewBox="0 0 24 24" width="17" height="17" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                                                    <path d="M3 6h18"/>
                                                    <path d="M8 6V4h8v2"/>
                                                    <path d="m19 6-1 14H6L5 6"/>
                                                    <path d="M10 11v5M14 11v5"/>
                                                </svg>
                                            </button>
                                                                        <button
                                                                            type="button"
                                                                            class="skill-edit-button"
                                                                            on:click=move |_| editing_skills.update(|names| {
                                                                                if let Some(index) = names.iter().position(|name| name == &child_name_for_edit) {
                                                                                    names.remove(index);
                                                                                } else {
                                                                                    names.push(child_name_for_edit.clone());
                                                                                }
                                                                            })
                                                                        >
                                                                            {if child_editing {
                                                                                view! {
                                                                                    <svg viewBox="0 0 24 24" width="17" height="17" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                                                                                        <path d="m5 12 4 4L19 6"/>
                                                                                    </svg>
                                                                                }.into_any()
                                                                            } else {
                                                                                view! {
                                                                                    <svg viewBox="0 0 24 24" width="17" height="17" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                                                                                        <path d="M12 20h9"/>
                                                                                        <path d="M16.5 3.5a2.12 2.12 0 0 1 3 3L8 18l-4 1 1-4Z"/>
                                                                                    </svg>
                                                                                }.into_any()
                                                                            }}
                                                                        </button>
                                                                    </div>
                                                                </div>
                                                                {if child_editing {
                                                                    view! {
                                                                        <textarea
                                                                            class="skill-edit-description"
                                                                            rows="2"
                                                                            aria-label="Descrição da habilidade"
                                                                            prop:value=child.description.clone()
                                                                            on:change=move |ev| {
                                                                                let value = event_target_value(&ev);
                                                                                let mut current = skill_items();
                                                                                if let Some(folder) = current.iter_mut().find(|item| item.children.iter().any(|child| child.name == child_name_for_description)) {
                                                                                    if let Some(skill) = folder.children.iter_mut().find(|child| child.name == child_name_for_description) {
                                                                                        skill.description = value;
                                                                                        save_skill_items(current);
                                                                                    }
                                                                                }
                                                                            }
                                                                        ></textarea>
                                                                    }.into_any()
                                                                } else {
                                                                    view! { <p>{child_description}</p> }.into_any()
                                                                }}
                                                            </div>
                                                        }
                                                    }).collect_view()}
                                                </div>
                                            </div>
                                        }.into_any()
                                    } else {
                                        view! { <p class="skill-folder-summary">{if folder_description.is_empty() { "Nenhuma descrição registrada.".to_string() } else { folder_description.clone() }}</p> }.into_any()
                                    }}
                                </div>
                            }.into_any()
                        }
                    }).collect_view()}
                </div>
            }
            .into_any()
        }
    };

    view! {
        <main class="shell" class:skill-drag-active=move || skill_dragging.get() data-theme=move || selected_theme.get()>
            <div
                class="skill-drag-gutter skill-drag-gutter-left"
                aria-hidden="true"
                on:dragover=|ev: web_sys::DragEvent| ev.prevent_default()
                on:drop=move |ev: web_sys::DragEvent| {
                    drop_skill_outside_folder(ev);
                    skill_dragging.set(false);
                }
            ></div>
            <div
                class="skill-drag-gutter skill-drag-gutter-right"
                aria-hidden="true"
                on:dragover=|ev: web_sys::DragEvent| ev.prevent_default()
                on:drop=move |ev: web_sys::DragEvent| {
                    drop_skill_outside_folder(ev);
                    skill_dragging.set(false);
                }
            ></div>
            <header class="topbar">
                <div>
                    <img class="site-logo" src="logo.png" alt="SAMSARA" />
                    <p>"Character Sheet Manager"</p>
                </div>
                <Show when=move || is_master>
                    <button type="button" class="mode-toggle" class:mode-toggle-active=move || master_mode.get()
                        on:click=move |_| {
                            if !master_mode.get() {
                                restore_own_sheet();
                                let active_sheet = sheet.get_untracked();
                                own_sheet.set(active_sheet.clone());
                                own_character_id.set(character_id.get_untracked());
                                own_portrait_path.set(active_sheet.portrait_path.clone());
                                own_critical_portrait_path.set(active_sheet.critical_portrait_path.clone());
                                master_mode.set(true);
                                resource_editing.set(false);
                                tab.set(3);
                                load_master_roster();
                                let current_session = session.get();
                                spawn_local(async move {
                                    match cloud::load_combat_state(&current_session).await {
                                        Ok(state) => combat_state.set(state),
                                        Err(error) => combat_error.set(error),
                                    }
                                });
                            } else {
                                restore_own_sheet();
                                master_mode.set(false);
                                tab.set(0);
                                resource_editing.set(false);
                            }
                        }>
                        {move || if master_mode.get() { "Modo Player" } else { "Modo Mestre" }}
                    </button>
                </Show>
                <Show when=move || !master_mode.get()>
                <label class="level level-control">
                    <span>"NÍVEL"</span>
                    <input
                        type="number"
                        min="1"
                        max="10"
                        aria-label="Nível do personagem"
                        prop:value=move || sheet.get().level.to_string()
                        on:input=move |ev| {
                            if let Ok(v) = event_target_value(&ev).parse::<u8>() {
                                sheet.update(|s| s.level = v.clamp(1, 10));
                            }
                        }
                    />
                </label>
                </Show>

            </header>

            <nav class="tabs" aria-label="Seções">
                <Show when=move || !master_mode.get()>
                    <button class:active=move || tab.get() == 0 on:click=move |_| tab.set(0)>"Personagem"</button>
                    <button class:active=move || tab.get() == 1 on:click=move |_| tab.set(1)>"Habilidades"</button>
                    <button class:active=move || tab.get() == 2 on:click=move |_| tab.set(2)>"Inventário"</button>
                    <button class:active=move || tab.get() == 3 on:click=move |_| tab.set(3)>"Fichas"</button>
                </Show>
                <Show when=move || master_mode.get()>
                    <button class:active=move || tab.get() == 3 on:click=move |_| { tab.set(3); load_master_roster(); }>"Mestre"</button>
                    <button class:active=move || tab.get() == 4 on:click=move |_| {
                        tab.set(4);
                        load_master_roster();
                        let current_session = session.get();
                        spawn_local(async move {
                            match cloud::load_combat_state(&current_session).await {
                                Ok(state) => combat_state.set(state),
                                Err(error) => combat_error.set(error),
                            }
                        });
                    }>"Turnos"</button>
                    <button class:active=move || tab.get() == 5 on:click=move |_| { tab.set(5); load_master_notes(); }>"Info"</button>
                    <button class:active=move || tab.get() == 6 on:click=move |_| { tab.set(6); load_combat_cards(); }>"Combate"</button>
                </Show>
            </nav>

            <section class="content">
                <Show when=move || tab.get() == 3 && master_mode.get() && is_master>
                    <section class="master-dashboard">
                        <div class="master-dashboard-heading">
                            <h2>"Painel do Mestre"</h2>
                            <div class="master-dashboard-actions">
                                <button
                                    type="button"
                                    class="resource-edit master-save-button"
                                    disabled=move || master_saving.get() || master_loading.get() || master_advancing_time.get() || master_survival_saving.get()
                                    on:click=move |_| save_master_roster()
                                >
                                    {move || if master_saving.get() { "Salvando..." } else { "Salvar" }}
                                </button>
                                <button
                                    type="button"
                                    class="master-advance-time"
                                aria-label="Passar um dia"
                                title="Passar um dia — avançar fome e sede"
                                disabled=move || master_advancing_time.get() || master_loading.get() || master_saving.get() || master_survival_saving.get()
                                on:click=move |_| advance_survival_day()
                            >
                                <svg viewBox="0 0 24 24" width="19" height="19" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                                    <path d="M7 3h10M7 21h10M8 3c0 4 2 5 4 7-2 2-4 3-4 7M16 3c0 4-2 5-4 7 2 2 4 3 4 7"/>
                                    <path d="M10 14h4"/>
                                </svg>
                                </button>
                            </div>
                        </div>
                        <section class="master-global-temperature">
                            <div class="master-global-temperature-heading">
                                <label for="master-temperature-slider">"Temperatura do ambiente"</label>
                                <strong>{move || format!("{} °C", master_temperature.get())}</strong>
                            </div>
                            <input
                                id="master-temperature-slider"
                                class="survival-temperature-slider"
                                type="range"
                                min="-30"
                                max="50"
                                step="1"
                                aria-label="Temperatura geral em graus Celsius"
                                prop:value=move || master_temperature.get().to_string()
                                on:input=move |ev| {
                                    if let Ok(value) = event_target_value(&ev).parse::<i32>() {
                                        master_temperature.set(value.clamp(-30, 50));
                                    }
                                }
                                on:change=move |ev| {
                                    if let Ok(value) = event_target_value(&ev).parse::<i32>() {
                                        save_roster_temperature(value.clamp(-30, 50));
                                    }
                                }
                            />
                            <div class="survival-range-labels"><span>"-30 °C"</span><span>"50 °C"</span></div>
                            <p>"A temperatura é aplicada a todas as fichas da campanha."</p>
                        </section>
                        <Show when=move || master_loading.get()><p>"Carregando fichas..."</p></Show>
                        <Show when=move || !master_error.get().is_empty()>
                            <p class="auth-error">{move || master_error.get()}</p>
                        </Show>
                        <div class="master-account-groups">
                            {move || {
                                let characters = master_characters.get();
                                let mut accounts = master_profiles.get();
                                for (character, _) in &characters {
                                    if !accounts.iter().any(|profile| profile.id == character.user_id) {
                                        let short_id = character.user_id.chars().take(8).collect::<String>();
                                        accounts.push(cloud::CloudProfile {
                                            id: character.user_id.clone(),
                                            username: format!("Conta {}", short_id),
                                        });
                                    }
                                }
                                accounts.sort_by(|left, right| {
                                    left.username.to_lowercase().cmp(&right.username.to_lowercase())
                                });
                                accounts.into_iter().map(|profile| {
                                    let account_id = profile.id;
                                    let account_name = profile.username;
                                    let account_characters = characters.iter()
                                        .filter(|(character, _)| character.user_id == account_id)
                                        .cloned()
                                        .collect::<Vec<_>>();
                                    let character_count = account_characters.len();
                                    view! {
                                        <section class="master-account-group">
                                            <div class="master-account-heading">
                                                <h3>{account_name}</h3>
                                                <span>{if character_count == 1 { "1 ficha".to_string() } else { format!("{} fichas", character_count) }}</span>
                                            </div>
                                            {if account_characters.is_empty() {
                                                view! {
                                                    <p class="master-account-empty">"Nenhuma ficha cadastrada."</p>
                                                }.into_any()
                                            } else {
                                                view! {
                                                    <div class="master-character-list">
                                                        {account_characters.into_iter().map(|(character, portrait)| {
                                let selected = character.clone();
                                let delete_target = StoredValue::new(character.clone());
                                let card_id = character.id.clone();
                                let show_card_id = card_id.clone();
                                let button_card_id = card_id.clone();
                                let values = &character.sheet_data;
                                let pv = values.get("pv").and_then(|v| v.as_i64()).unwrap_or(0);
                                let san = values.get("san").and_then(|v| v.as_i64()).unwrap_or(0);
                                let pm = values.get("pm").and_then(|v| v.as_i64()).unwrap_or(0);
                                let pm_label = if values.get("race").and_then(serde_json::Value::as_str) == Some("Pesadelo") {
                                    "Sofrimento"
                                } else {
                                    "PM"
                                };
                                let hunger_value = values.get("hunger_state").and_then(serde_json::Value::as_str).unwrap_or("Normal").to_string();
                                let thirst_value = values.get("thirst_state").and_then(serde_json::Value::as_str).unwrap_or("Normal").to_string();
                                let hunger_card_id = card_id.clone();
                                let thirst_card_id = card_id.clone();
                                view! {
                                    <article class="master-character-card">
                                        <div class="master-character-portrait">
                                            {if let Some(url) = portrait {
                                                view! { <img src=url alt="Retrato do personagem"/> }.into_any()
                                            } else {
                                                view! { <span>{if pv > 0 { "Sem retrato" } else { "Sem portrait crítico" }}</span> }.into_any()
                                            }}
                                        </div>
                                        <div class="master-character-info">
                                            <h3>{character.name.clone()}</h3>
                                            <p>{format!("PV: {} • SAN: {} • {}: {}", pv, san, pm_label, pm)}</p>
                                            <div class="master-character-survival">
                                                <label>
                                                    "Fome"
                                                    <select
                                                        prop:value=hunger_value
                                                        disabled=move || master_survival_saving.get() || master_advancing_time.get() || master_saving.get() || master_loading.get()
                                                        on:change=move |ev| update_roster_survival(hunger_card_id.clone(), "hunger_state", event_target_value(&ev))
                                                    >
                                                        <option value="Cheio">"Cheio"</option>
                                                        <option value="Normal">"Normal"</option>
                                                        <option value="Fome">"Fome"</option>
                                                        <option value="Desnutrição">"Desnutrição"</option>
                                                    </select>
                                                </label>
                                                <label>
                                                    "Sede"
                                                    <select
                                                        prop:value=thirst_value
                                                        disabled=move || master_survival_saving.get() || master_advancing_time.get() || master_saving.get() || master_loading.get()
                                                        on:change=move |ev| update_roster_survival(thirst_card_id.clone(), "thirst_state", event_target_value(&ev))
                                                    >
                                                        <option value="Hidratado">"Hidratado"</option>
                                                        <option value="Normal">"Normal"</option>
                                                        <option value="Sede">"Sede"</option>
                                                        <option value="Desidratado">"Desidratado"</option>
                                                    </select>
                                                </label>
                                            </div>
                                        </div>
                                        <div class="master-character-actions">
                                            <button type="button" on:click=move |_| {
                                                let current = selected.clone();
                                                let mut loaded = serde_json::from_value::<Sheet>(current.sheet_data.clone()).unwrap_or_default();
                                                let normal_path = loaded.portrait_path.clone().or(current.portrait_path.clone());
                                                let critical_path = loaded.critical_portrait_path.clone();
                                                if loaded.portrait_path.is_none() {
                                                    loaded.portrait_path = normal_path.clone();
                                                }
                                                sheet.set(loaded);
                                                character_id.set(current.id.clone());
                                                portrait_url.set(None);
                                                critical_portrait_url.set(None);
                                                viewing_as_master.set(true);
                                                viewing_master_owner_id.set(Some(current.user_id.clone()));
                                                master_mode.set(false);
                                                tab.set(0);
                                                if let Some(path) = normal_path {
                                                    let auth_session = session.get();
                                                    spawn_local(async move {
                                                        if let Ok(url) = cloud::portrait_signed_url(&auth_session, &path).await {
                                                            portrait_url.set(Some(url));
                                                        }
                                                    });
                                                }
                                                if let Some(path) = critical_path {
                                                    let auth_session = session.get();
                                                    spawn_local(async move {
                                                        if let Ok(url) = cloud::portrait_signed_url(&auth_session, &path).await {
                                                            critical_portrait_url.set(Some(url));
                                                        }
                                                    });
                                                }
                                                save_status.set("Ficha aberta em modo Mestre.".to_string());
                                            }>"Abrir ficha"</button>
                                            <Show when=move || master_delete_pending.get() == show_card_id.clone()>
                                                <button type="button" class="inventory-icon-button inventory-delete-icon master-delete-icon" aria-label="Confirmar exclusão da ficha" title="Confirmar exclusão" on:click=move |_| {
                                                    let auth_session = session.get();
                                                    let target = delete_target.get_value();
                                                    spawn_local(async move {
                                                        match cloud::delete_character_as_master(&auth_session, &target).await {
                                                            Ok(()) => {
                                                                master_characters.update(|items| items.retain(|(item, _)| item.id != target.id));
                                                                master_roster_revision.update(|revision| *revision = revision.wrapping_add(1));
                                                                master_delete_pending.set(String::new());
                                                            }
                                                            Err(error) => master_error.set(error),
                                                        }
                                                    });
                                                }><svg viewBox="0 0 24 24" width="17" height="17" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                                                    <path d="M3 6h18"/>
                                                    <path d="M8 6V4h8v2"/>
                                                    <path d="m19 6-1 14H6L5 6"/>
                                                    <path d="M10 11v5M14 11v5"/>
                                                </svg></button>
                                            </Show>
                                            <button type="button" class="inventory-icon-button inventory-delete-icon master-delete-icon" aria-label="Excluir ficha" title="Excluir ficha" on:click=move |_| master_delete_pending.set(button_card_id.clone())><svg viewBox="0 0 24 24" width="17" height="17" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                                                    <path d="M3 6h18"/>
                                                    <path d="M8 6V4h8v2"/>
                                                    <path d="m19 6-1 14H6L5 6"/>
                                                    <path d="M10 11v5M14 11v5"/>
                                                </svg></button>
                                        </div>
                                    </article>
                                }
                                                        }).collect_view()}
                                                    </div>
                                                }.into_any()
                                            }}
                                        </section>
                                    }
                                }).collect_view()
                            }}
                        </div>
                    </section>
                </Show>
                <Show when=move || tab.get() == 4 && master_mode.get() && is_master>
                    <section class="turns-dashboard">
                        <h2>"Turnos"</h2>
                        <Show when=move || !combat_error.get().is_empty()>
                            <p class="auth-error">{move || combat_error.get()}</p>
                        </Show>
                        <Show when=move || !combat_state.get().as_ref().map(|state| state.is_active).unwrap_or(false)>
                            <p class="hint">"Organize a ordem de ação dos personagens durante o combate."</p>
                            <button type="button" class="resource-edit" on:click=move |_| {
                                combat_setup_open.set(true);
                                combat_selected.set(Vec::new());
                                load_master_roster();
                            }>"Iniciar combate"</button>
                            <Show when=move || combat_setup_open.get()>
                                <div class="combat-setup">
                                    <h3>"Participantes"</h3>
                                    <p class="hint">"Selecione as fichas que participarão deste combate."</p>
                                    {move || master_characters.get().into_iter().map(|(character, _)| {
                                        let id = character.id.clone();
                                        let checked_id = id.clone();
                                        let change_id = id.clone();
                                        let label = character.name.clone();
                                        view! {
                                            <label class="combat-select-row">
                                                <input type="checkbox"
                                                    prop:checked=move || combat_selected.get().contains(&checked_id)
                                                    on:change=move |ev| {
                                                        let checked = ev.target().and_then(|target| target.dyn_into::<web_sys::HtmlInputElement>().ok()).map(|input| input.checked()).unwrap_or(false);
                                                        combat_selected.update(|items| {
                                                            if checked {
                                                                if !items.contains(&change_id) { items.push(change_id.clone()); }
                                                            } else {
                                                                items.retain(|item| item != &change_id);
                                                            }
                                                        });
                                                    }
                                                />
                                                <span>{label}</span>
                                            </label>
                                        }
                                    }).collect_view()}
                                    <div class="combat-actions">
                                        <button type="button" class="resource-edit" on:click=move |_| {
                                            let selected_ids = combat_selected.get();
                                            let participants: Vec<cloud::CombatParticipant> = master_characters.get().into_iter()
                                                .filter(|(character, _)| selected_ids.contains(&character.id))
                                                .map(|(character, _)| cloud::CombatParticipant {
                                                    character_id: character.id,
                                                    name: character.name,
                                                    user_id: character.user_id,
                                                    notes: String::new(),
                                                    condition_name: String::new(),
                                                    condition_description: String::new(),
                                                    conditions: Vec::new(),
                                                }).collect();
                                            if participants.is_empty() {
                                                combat_error.set("Selecione pelo menos um personagem.".to_string());
                                                return;
                                            }
                                            let mut user_ids: Vec<String> = participants.iter().map(|p| p.user_id.clone()).collect();
                                            user_ids.sort();
                                            user_ids.dedup();
                                            let state = cloud::CombatState {
                                                id: 1,
                                                is_active: true,
                                                participant_user_ids: user_ids,
                                                turn_order: participants,
                                                current_index: 0,
                                                round: 1,
                                            };
                                            persist_combat_state(session.get(), state, combat_state.clone(), combat_error.clone());
                                            combat_setup_open.set(false);
                                            combat_error.set(String::new());
                                        }>"Começar combate"</button>
                                        <button type="button" class="resource-edit" on:click=move |_| combat_setup_open.set(false)>"Cancelar"</button>
                                    </div>
                                </div>
                            </Show>
                        </Show>
                        <Show when=move || combat_state.get().as_ref().map(|state| state.is_active).unwrap_or(false)>
                            <div class="combat-current-turn">
                                <span>"Turno atual"</span>
                                <strong>{move || combat_state.get().and_then(|state| state.turn_order.get(state.current_index).map(|p| p.name.clone())).unwrap_or_else(|| "—".to_string())}</strong>
                                <small>{move || format!("Rodada {}", combat_state.get().map(|state| state.round).unwrap_or(1))}</small>
                            </div>
                            <h3>"Ordem de ação"</h3>
                            <p class="hint">"Arraste os personagens para reorganizar a ordem ou dê dois cliques em um jogador para dar a vez a ele imediatamente. A alteração é sincronizada com os jogadores."</p>
                            <ol class="turn-order-list">
                                {move || combat_state.get().map(|state| { let current_index = state.current_index; state.turn_order.into_iter().enumerate().map(|(index, participant)| {
                                    let id = participant.character_id.clone();
                                    let drag_id = id.clone();
                                    let drop_id = id.clone();
                                    let manual_turn_id = id.clone();
                                    let expand_id = id.clone();
                                    let expand_label_id = id.clone();
                                    let show_details_id = id.clone();
                                    let notes_id = id.clone();
                                    let condition_id = id.clone();
                                    let assigned_conditions = if participant.conditions.is_empty() {
                                        if participant.condition_name.is_empty() { Vec::new() } else {
                                            vec![cloud::CombatCondition {
                                                name: participant.condition_name.clone(),
                                                description: participant.condition_description.clone(),
                                            }]
                                        }
                                    } else {
                                        participant.conditions.clone()
                                    };
                                    let is_current = index == current_index;
                                    view! {
                                        <li class:current-turn=is_current draggable="true"
                                            on:dragstart=move |ev: web_sys::DragEvent| {
                                                if let Some(data) = ev.data_transfer() {
                                                    let _ = data.set_data("text/plain", &drag_id);
                                                    data.set_effect_allowed("move");
                                                }
                                            }
                                            on:dragover=|ev: web_sys::DragEvent| ev.prevent_default()
                                            on:drop=move |ev: web_sys::DragEvent| {
                                                ev.prevent_default();
                                                let source = ev.data_transfer().and_then(|data| data.get_data("text/plain").ok()).unwrap_or_default();
                                                let Some(mut next) = combat_state.get_untracked() else { return; };
                                                let active_id = next.turn_order.get(next.current_index).map(|p| p.character_id.clone());
                                                if let (Some(from), Some(to)) = (
                                                    next.turn_order.iter().position(|p| p.character_id == source),
                                                    next.turn_order.iter().position(|p| p.character_id == drop_id)
                                                ) {
                                                    let moved = next.turn_order.remove(from);
                                                    next.turn_order.insert(to, moved);
                                                    next.current_index = active_id.and_then(|active| next.turn_order.iter().position(|p| p.character_id == active)).unwrap_or(0);
                                                    persist_combat_state(session.get(), next, combat_state.clone(), combat_error.clone());
                                                }
                                            }
                                        >
                                            <div
                                                class="turn-player-row"
                                                title="Dê dois cliques para dar a vez a este jogador"
                                                on:dblclick=move |_| {
                                                    if let Some(mut next) = combat_state.get_untracked() {
                                                        if let Some(selected_index) = next.turn_order.iter()
                                                            .position(|player| player.character_id == manual_turn_id)
                                                        {
                                                            if next.current_index != selected_index {
                                                                next.current_index = selected_index;
                                                                persist_combat_state(
                                                                    session.get(),
                                                                    next,
                                                                    combat_state.clone(),
                                                                    combat_error.clone(),
                                                                );
                                                            }
                                                        }
                                                    }
                                                }
                                            >
                                                <span class="turn-drag-handle">"⠿"</span>
                                                <span class="turn-position">{index + 1}</span>
                                                <span class="turn-player-name">{participant.name.clone()}</span>
                                                {if is_current { view! { <small>"Em ação"</small> }.into_any() } else { view! { <span></span> }.into_any() }}
                                                <button type="button" class="turn-expand-button"
                                                    aria-label="Abrir observações e condição"
                                                    on:click=move |ev| {
                                                        ev.stop_propagation();
                                                        if expanded_turn_player.get_untracked() == expand_id {
                                                            expanded_turn_player.set(String::new());
                                                        } else {
                                                            expanded_turn_player.set(expand_id.clone());
                                                        }
                                                    }
                                                    on:dblclick=|ev: web_sys::MouseEvent| ev.stop_propagation()
                                                >
                                                    {move || if expanded_turn_player.get() == expand_label_id { "⌄" } else { "›" }}
                                                </button>
                                            </div>
                                            <Show when=move || expanded_turn_player.get() == show_details_id>
                                                <div class="turn-player-details">
                                                    <label>
                                                        <span>"Observações"</span>
                                                        <textarea rows="3" placeholder="Anotações para este jogador..."
                                                            prop:value=participant.notes.clone()
                                                            on:change={
                                                                let notes_id = notes_id.clone();
                                                                move |ev| {
                                                                    let value = event_target_value(&ev);
                                                                    if let Some(mut next) = combat_state.get_untracked() {
                                                                        for target in &mut next.turn_order {
                                                                            if target.character_id == notes_id {
                                                                                target.notes = value.clone();
                                                                                break;
                                                                            }
                                                                        }
                                                                        persist_combat_state(session.get(), next, combat_state.clone(), combat_error.clone());
                                                                    }
                                                                }
                                                            }
                                                        ></textarea>
                                                    </label>
                                                    <label>
                                                        <span>"Adicionar condição"</span>
                                                        <select
                                                            on:change={
                                                                let condition_id = condition_id.clone();
                                                                move |ev| {
                                                                    let selected = event_target_value(&ev);
                                                                    if selected.is_empty() { return; }
                                                                    let Some(condition) = conditions_library.get().into_iter().find(|item| item.name == selected) else { return; };
                                                                    if let Some(mut next) = combat_state.get_untracked() {
                                                                        for target in &mut next.turn_order {
                                                                            if target.character_id == condition_id {
                                                                                if target.conditions.is_empty() && !target.condition_name.is_empty() {
                                                                                    target.conditions.push(cloud::CombatCondition {
                                                                                        name: target.condition_name.clone(),
                                                                                        description: target.condition_description.clone(),
                                                                                    });
                                                                                }
                                                                                if !target.conditions.iter().any(|item| item.name.eq_ignore_ascii_case(&condition.name)) {
                                                                                    target.conditions.push(cloud::CombatCondition {
                                                                                        name: condition.name.clone(),
                                                                                        description: condition.description.clone(),
                                                                                    });
                                                                                }
                                                                                target.condition_name.clear();
                                                                                target.condition_description.clear();
                                                                                break;
                                                                            }
                                                                        }
                                                                        persist_combat_state(session.get(), next, combat_state.clone(), combat_error.clone());
                                                                    }
                                                                }
                                                            }
                                                        >
                                                            <option value="">"Selecione para adicionar..."</option>
                                                            {move || conditions_library.get().into_iter().map(|condition| {
                                                                let name = condition.name.clone();
                                                                view! { <option value=name.clone()>{name.clone()}</option> }
                                                            }).collect_view()}
                                                        </select>
                                                    </label>
                                                    <div class="turn-assigned-conditions">
                                                        <strong>"Condições ativas"</strong>
                                                        {if assigned_conditions.is_empty() {
                                                            view! { <p class="turn-detail-hint">"Nenhuma condição atribuída."</p> }.into_any()
                                                        } else {
                                                            view! {
                                                                <div class="turn-condition-list">
                                                                    {assigned_conditions.clone().into_iter().map(|condition| {
                                                                        let remove_id = condition_id.clone();
                                                                        let remove_name = condition.name.clone();
                                                                        view! {
                                                                            <div class="turn-condition-item">
                                                                                <div class="turn-condition-preview">
                                                                                    <strong>{condition.name}</strong>
                                                                                    <span>{condition.description}</span>
                                                                                </div>
                                                                                <button type="button" class="turn-condition-remove"
                                                                                    on:click=move |_| {
                                                                                        if let Some(mut next) = combat_state.get_untracked() {
                                                                                            for target in &mut next.turn_order {
                                                                                                if target.character_id == remove_id {
                                                                                                    if target.conditions.is_empty() && !target.condition_name.is_empty() {
                                                                                                        target.conditions.push(cloud::CombatCondition {
                                                                                                            name: target.condition_name.clone(),
                                                                                                            description: target.condition_description.clone(),
                                                                                                        });
                                                                                                    }
                                                                                                    target.conditions.retain(|item| item.name != remove_name);
                                                                                                    target.condition_name.clear();
                                                                                                    target.condition_description.clear();
                                                                                                    break;
                                                                                                }
                                                                                            }
                                                                                            persist_combat_state(session.get(), next, combat_state.clone(), combat_error.clone());
                                                                                        }
                                                                                    }
                                                                                ><svg viewBox="0 0 24 24" width="17" height="17" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                                                    <path d="M3 6h18"/>
                                                    <path d="M8 6V4h8v2"/>
                                                    <path d="m19 6-1 14H6L5 6"/>
                                                    <path d="M10 11v5M14 11v5"/>
                                                </svg></button>
                                                                            </div>
                                                                        }
                                                                    }).collect_view()}
                                                                </div>
                                                            }.into_any()
                                                        }}
                                                    </div>
                                                </div>
                                            </Show>
                                        </li>
                                    }
                                }).collect_view() }).unwrap_or_default()}
                            </ol>
                            <div class="combat-actions">
                                <button type="button" class="resource-edit" on:click=move |_| {
                                    if let Some(mut next) = combat_state.get_untracked() {
                                        if !next.turn_order.is_empty() {
                                            next.current_index += 1;
                                            if next.current_index >= next.turn_order.len() {
                                                next.current_index = 0;
                                                next.round += 1;
                                            }
                                            persist_combat_state(session.get(), next, combat_state.clone(), combat_error.clone());
                                        }
                                    }
                                }>"Avançar turno"</button>
                                <button type="button" class="danger" on:click=move |_| {
                                    if let Some(mut next) = combat_state.get_untracked() {
                                        next.is_active = false;
                                        next.participant_user_ids.clear();
                                        next.turn_order.clear();
                                        next.current_index = 0;
                                        next.round = 1;
                                        persist_combat_state(session.get(), next, combat_state.clone(), combat_error.clone());
                                    }
                                    combat_setup_open.set(false);
                                }>"Encerrar combate"</button>
                            </div>
                        </Show>
                    </section>
                </Show>

                <Show when=move || tab.get() == 5 && master_mode.get() && is_master>
                    <master_info::MasterInfo notes=master_info_notes />
                </Show>

                <Show when=move || tab.get() == 6 && master_mode.get() && is_master>
                    <combat_cards::CombatCards
                        cards=combat_cards
                        card_name=combat_card_name
                        pv=combat_card_pv
                        pv_max=combat_card_pv_max
                        pm=combat_card_pm
                        pm_max=combat_card_pm_max
                        stats=combat_card_stats
                        form_open=combat_card_form_open
                        loading=combat_cards_loading
                        saving=combat_cards_saving
                        error=combat_cards_error
                        session=session
                    />
                </Show>

                <Show when=move || tab.get() == 0 && !master_mode.get()>
                    <div class="character-profile-layout">
                        <div class="portrait-card">
                            <button
                                type="button"
                                class="portrait-upload"
                                class:uploading=move || portrait_uploading.get()
                                class:has-portrait=move || {
                                    if sheet.get().pv <= 0 {
                                        critical_portrait_url.get().is_some()
                                    } else {
                                        portrait_url.get().is_some()
                                    }
                                }
                                disabled=move || portrait_uploading.get() || viewing_as_master.get()
                                title="Gerenciar retratos"
                                aria-label="Gerenciar retrato normal e portrait crítico"
                                on:click=move |_| portrait_manager_open.set(true)
                            >
                                {move || {
                                    let is_critical = sheet.get().pv <= 0;
                                    let current_url = if is_critical {
                                        critical_portrait_url.get()
                                    } else {
                                        portrait_url.get()
                                    };
                                    match current_url {
                                        Some(url) => view! {
                                            <img
                                                class="character-portrait"
                                                src=url
                                                alt=if is_critical { "Portrait crítico" } else { "Retrato normal" }
                                                on:error=move |_| {
                                                    let retry_signal = if is_critical {
                                                        critical_portrait_load_retry
                                                    } else {
                                                        portrait_load_retry
                                                    };
                                                    if !retry_signal.get_untracked() {
                                                        retry_signal.set(true);
                                                        let path = if is_critical {
                                                            sheet.get_untracked().critical_portrait_path
                                                        } else {
                                                            sheet.get_untracked().portrait_path
                                                        };
                                                        if let Some(path) = path {
                                                            let current_session = session.get_untracked();
                                                            let target_url = if is_critical {
                                                                critical_portrait_url
                                                            } else {
                                                                portrait_url
                                                            };
                                                            spawn_local(async move {
                                                                match cloud::portrait_signed_url(&current_session, &path).await {
                                                                    Ok(url) => target_url.set(Some(url)),
                                                                    Err(error) => save_status.set(format!("Não foi possível carregar o retrato: {}", error)),
                                                                }
                                                            });
                                                        } else {
                                                            save_status.set(if is_critical {
                                                                "O portrait crítico ainda não foi configurado.".to_string()
                                                            } else {
                                                                "O endereço do retrato não está salvo na ficha. Tente selecionar a imagem novamente.".to_string()
                                                            });
                                                        }
                                                    } else {
                                                        save_status.set("Não foi possível carregar o retrato do Supabase. Verifique o bucket 'portraits' e as permissões de leitura.".to_string());
                                                    }
                                                }
                                            />
                                        }.into_any(),
                                        None => view! {
                                            <div class="portrait-placeholder">
                                                <span>{if is_critical { "Portrait crítico não configurado" } else { "Sem imagem" }}</span>
                                            </div>
                                        }.into_any(),
                                    }
                                }}
                                <span class="portrait-upload-icon" aria-hidden="true">
                                    <svg viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
                                        <path d="M4 7h3l1.5-2h7L17 7h3v12H4z"/>
                                        <circle cx="12" cy="13" r="3.2"/>
                                        <path d="M18 3v4M16 5h4"/>
                                    </svg>
                                </span>
                            </button>
                        </div>
                        <Show when=move || crop_source.get().is_some()>
                            <div class="portrait-crop-backdrop">
                                <section class="portrait-crop-dialog" role="dialog" aria-modal="true" aria-label="Ajustar retrato">
                                    <h2>"Ajustar retrato"</h2>
                                    <p>"Arraste a imagem para ajustar a posição. Use a roda do mouse para aproximar ou afastar."</p>
                                    <div
                                        class="portrait-crop-preview"
                                        on:pointermove=move |ev: web_sys::PointerEvent| {
                                            if ev.buttons() == 1 {
                                                crop_x.update(|v| *v = (*v + ev.movement_x() as f64 / 2.8).clamp(-50.0, 50.0));
                                                crop_y.update(|v| *v = (*v + ev.movement_y() as f64 / 4.0).clamp(-50.0, 50.0));
                                            }
                                        }
                                        on:wheel=move |ev: web_sys::WheelEvent| {
                                            ev.prevent_default();
                                            let step = if ev.delta_y() < 0.0 { 0.08 } else { -0.08 };
                                            crop_zoom.update(|v| *v = (*v + step).clamp(1.0, 4.0));
                                        }
                                    >
                                        {move || crop_source.get().map(|src| view! {
                                            <img src=src alt="Prévia do recorte" draggable="false"
                                                style=move || format!(
                                                    "transform: translate({}%, {}%) scale({});",
                                                    crop_x.get(), crop_y.get(), crop_zoom.get()
                                                )
                                            />
                                        })}
                                    </div>
                                    <p class="portrait-crop-hint">"Arraste a imagem para ajustar a posição horizontal e vertical. Use a roda do mouse para controlar o zoom."</p>
                                    <button class="secondary-button portrait-reset-button" type="button" title="Centralizar e redefinir zoom" aria-label="Centralizar e redefinir zoom"
                                        on:click=move |_| {
                                            crop_zoom.set(1.0);
                                            crop_x.set(0.0);
                                            crop_y.set(0.0);
                                        }
                                    >
                                        <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                                            <circle cx="12" cy="12" r="3"></circle>
                                            <path d="M12 2v3M12 19v3M2 12h3M19 12h3"></path>
                                        </svg>
                                    </button>
                                    <div class="portrait-crop-actions">
                                        <button class="secondary-button" type="button"
                                            disabled=move || portrait_uploading.get()
                                            on:click=move |_| {
                                                if let Some(url) = crop_source.get() {
                                                    let _ = web_sys::Url::revoke_object_url(&url);
                                                }
                                                crop_source.set(None);
                                            }
                                        >"Cancelar"</button>
                                        <button type="button" disabled=move || portrait_uploading.get()
                                            on:click=move |_| {
                                                if let Some(url) = crop_source.get() {
                                                    confirm_portrait_crop(
                                                        url, crop_zoom.get(), crop_x.get(), crop_y.get(),
                                                        session.get(), character_id.get(), sheet.clone(),
                                                        save_status.clone(), portrait_url.clone(),
                                                        critical_portrait_url.clone(), portrait_uploading.clone(),
                                                        portrait_load_retry.clone(), critical_portrait_load_retry.clone(),
                                                        crop_source.clone(), crop_target_critical.get()
                                                    );
                                                }
                                            }
                                        >{move || if portrait_uploading.get() { "Processando..." } else { "Confirmar recorte" }}</button>
                                    </div>
                                </section>
                            </div>
                        </Show>
                        <div class="form-grid character-profile-fields">
                            <label>
                                "Nome"
                                <input prop:value=move || sheet.get().name.clone() on:input=move |ev| sheet.update(|s| s.name = event_target_value(&ev)) />
                            </label>
                            <label>
                                "Raça"
                                <select prop:value=move || sheet.get().race.clone() on:change=move |ev| {
                                    let selected = event_target_value(&ev);
                                    sheet.update(|s| {
                                        s.race = selected.clone();
                                        let opts = specialization_options_for_race(&selected);
                                        if opts.is_empty() { s.specialization.clear(); }
                                        else if !opts.iter().any(|opt| *opt == s.specialization.as_str()) {
                                            s.specialization = opts[0].to_string();
                                        }
                                    });
                                }>
                                    <option value="" selected=move || sheet.get().race.is_empty()>"Selecione"</option>
                                    <option value="Humano" selected=move || sheet.get().race == "Humano">"Humano"</option>
                                    <option value="Pesadelo" selected=move || sheet.get().race == "Pesadelo">"Pesadelo"</option>
                                    <option value="Áureo" selected=move || sheet.get().race == "Áureo">"Áureo"</option>
                                </select>
                            </label>
                            <label>
                                "Especialização"
                                <select prop:value=move || sheet.get().specialization.clone() on:change=move |ev| sheet.update(|s| s.specialization = event_target_value(&ev))>
                                    <option value="" selected=move || sheet.get().specialization.is_empty()>"Selecione"</option>
                                    {move || specialization_options_for_race(&sheet.get().race).into_iter().map(|opt| {
                                        let selected = sheet.get().specialization == opt;
                                        view! { <option value={opt} selected={selected}>{opt}</option> }
                                    }).collect_view()}
                                </select>
                            </label>
                            <label>
                                "Comunidade"
                                <select prop:value=move || sheet.get().community.clone() on:change=move |ev| sheet.update(|s| s.community = event_target_value(&ev))>
                                    <option value="" selected=move || sheet.get().community.is_empty()>"Selecione"</option>
                                    <option value="Pântano" selected=move || sheet.get().community == "Pântano">"Pântano"</option>
                                    <option value="Tundra" selected=move || sheet.get().community == "Tundra">"Tundra"</option>
                                    <option value="Cidade" selected=move || sheet.get().community == "Cidade">"Cidade"</option>
                                    <option value="Nômade" selected=move || sheet.get().community == "Nômade">"Nômade"</option>
                                    <option value="Deserto" selected=move || sheet.get().community == "Deserto">"Deserto"</option>
                                </select>
                            </label>
                            <label>
                                "Classe"
                                <select prop:value=move || sheet.get().class_name.clone() on:change=move |ev| sheet.update(|s| s.class_name = event_target_value(&ev))>
                                    <option value="" selected=move || sheet.get().class_name.is_empty()>"Selecione"</option>
                                    <option value="Médico" selected=move || sheet.get().class_name == "Médico">"Médico"</option>
                                    <option value="Artífice" selected=move || sheet.get().class_name == "Artífice">"Artífice"</option>
                                    <option value="Engenheiro" selected=move || sheet.get().class_name == "Engenheiro">"Engenheiro"</option>
                                    <option value="Magus" selected=move || sheet.get().class_name == "Magus">"Magus"</option>
                                    <option value="Cozinheiro" selected=move || sheet.get().class_name == "Cozinheiro">"Cozinheiro"</option>
                                    <option value="Rushdown" selected=move || sheet.get().class_name == "Rushdown">"Rushdown"</option>
                                    <option value="Sobrevivente" selected=move || sheet.get().class_name == "Sobrevivente">"Sobrevivente"</option>
                                    <option value="Artista" selected=move || sheet.get().class_name == "Artista">"Artista"</option>
                                    <option value="Adaptado" selected=move || sheet.get().class_name == "Adaptado">"Adaptado"</option>
                                </select>
                            </label>
                        </div>
                    </div>

                    <Show when=move || portrait_manager_open.get() && !viewing_as_master.get()>
                        <div
                            class="portrait-manager-backdrop"
                            role="presentation"
                            on:click=move |_| portrait_manager_open.set(false)
                        >
                            <section
                                class="portrait-manager-dialog"
                                role="dialog"
                                aria-modal="true"
                                aria-label="Gerenciar retratos"
                                on:click=|ev: web_sys::MouseEvent| ev.stop_propagation()
                            >
                                <div class="portrait-manager-heading">
                                    <div>
                                        <h2>"Retratos do personagem"</h2>
                                        <p>"Escolha qual retrato deseja adicionar ou trocar."</p>
                                    </div>
                                    <button
                                        type="button"
                                        class="portrait-manager-close"
                                        aria-label="Fechar"
                                        on:click=move |_| portrait_manager_open.set(false)
                                    >"×"</button>
                                </div>
                                <div class="portrait-manager-options">
                                    <label class="portrait-option">
                                        <span class="portrait-option-title">"Normal"</span>
                                        <div class="portrait-option-preview">
                                            <Show when=move || portrait_url.get().is_some() fallback=|| view! {
                                                <div class="portrait-option-empty">"Sem retrato normal"</div>
                                            }>
                                                <img src=move || portrait_url.get().unwrap_or_default() alt="Retrato normal"/>
                                            </Show>
                                        </div>
                                        <span class="portrait-option-action">"Selecionar / trocar"</span>
                                        <input
                                            class="portrait-file-input"
                                            type="file"
                                            accept="image/jpeg,image/png,image/webp"
                                            disabled=move || portrait_uploading.get() || viewing_as_master.get()
                                            on:change=move |ev| {
                                                handle_portrait_change(
                                                    ev, false, crop_source.clone(), crop_zoom.clone(),
                                                    crop_x.clone(), crop_y.clone(), crop_target_critical.clone(),
                                                    portrait_manager_open.clone(), save_status.clone()
                                                );
                                            }
                                        />
                                    </label>
                                    <label class="portrait-option">
                                        <span class="portrait-option-title">"Portrait crítico"</span>
                                        <div class="portrait-option-preview">
                                            <Show when=move || critical_portrait_url.get().is_some() fallback=|| view! {
                                                <div class="portrait-option-empty">"Ainda não definido"</div>
                                            }>
                                                <img src=move || critical_portrait_url.get().unwrap_or_default() alt="Portrait crítico"/>
                                            </Show>
                                        </div>
                                        <span class="portrait-option-action">"Selecionar / trocar"</span>
                                        <input
                                            class="portrait-file-input"
                                            type="file"
                                            accept="image/jpeg,image/png,image/webp"
                                            disabled=move || portrait_uploading.get() || viewing_as_master.get()
                                            on:change=move |ev| {
                                                handle_portrait_change(
                                                    ev, true, crop_source.clone(), crop_zoom.clone(),
                                                    crop_x.clone(), crop_y.clone(), crop_target_critical.clone(),
                                                    portrait_manager_open.clone(), save_status.clone()
                                                );
                                            }
                                        />
                                    </label>
                                </div>
                                <p class="portrait-manager-status">
                                    {move || if sheet.get().pv > 0 {
                                        "Com PV acima de 0, o retrato normal será exibido."
                                    } else {
                                        "Com PV igual ou abaixo de 0, o portrait crítico será exibido."
                                    }}
                                </p>
                                <button
                                    type="button"
                                    class="portrait-manager-done"
                                    on:click=move |_| portrait_manager_open.set(false)
                                >"Fechar"</button>
                            </section>
                        </div>
                    </Show>

                    <h2>"Recursos"</h2>
                    <div class="resource-grid">
                        <div class="resource-card resource-pv">
                            <strong>"PV"</strong>
                            <div class="resource-control" class:resource-low=move || { let s = sheet.get(); let max = if s.pv_max > 0 { s.pv_max } else { s.pv.max(1) }; s.pv <= max / 4 && s.pv <= max } class:resource-overflow=move || { let s = sheet.get(); let max = if s.pv_max > 0 { s.pv_max } else { s.pv.max(1) }; s.pv > max }>
                                <button type="button" aria-label="Diminuir vida em 5" on:click=move |_| sheet.update(|s| s.pv = s.pv.saturating_sub(5))>"≪"</button>
                                <button type="button" aria-label="Diminuir vida em 1" on:click=move |_| sheet.update(|s| s.pv = s.pv.saturating_sub(1))>"‹"</button>
                                <div class="resource-meter">
                                    <div class="resource-meter-fill" style:width=move || { let s = sheet.get(); let max = if s.pv_max > 0 { s.pv_max } else { s.pv.max(1) }; format!("{}%", (s.pv.max(0).min(max) as f64 / max as f64 * 100.0)) }></div>
                                    <span>{move || sheet.get().pv.to_string()}</span>
                                    <span class="resource-value-separator">"/"</span>
                                    <span class:resource-max-hidden=move || resource_editing.get()>{move || { let s = sheet.get(); if s.pv_max > 0 { s.pv_max } else { s.pv.max(1) } }}</span>
                                    
                                    <input class="resource-inline-max" type="number" min="0" aria-label="Máximo de vida" class:resource-inline-max-visible=move || resource_editing.get() prop:value=move || { let s = sheet.get(); if s.pv_max > 0 { s.pv_max } else { s.pv.max(1) }.to_string() } on:input=move |ev| { if let Ok(v) = event_target_value(&ev).parse::<i32>() { sheet.update(|s| { s.pv_max = v.max(0); }); } } />
                                </div>
                                <button type="button" aria-label="Aumentar vida em 1" on:click=move |_| sheet.update(|s| s.pv = s.pv.saturating_add(1))>"›"</button>
                                <button type="button" aria-label="Aumentar vida em 5" on:click=move |_| sheet.update(|s| s.pv = s.pv.saturating_add(5))>"≫"</button>
                            </div>
                        </div>
                        <div class="resource-card resource-san">
                            <strong>"SAN"</strong>
                            <div class="resource-control" class:resource-low=move || { let s = sheet.get(); let max = if s.san_max > 0 { s.san_max } else { s.san.max(1) }; s.san <= max / 4 && s.san <= max } class:resource-overflow=move || { let s = sheet.get(); let max = if s.san_max > 0 { s.san_max } else { s.san.max(1) }; s.san > max }>
                                <button type="button" aria-label="Diminuir sanidade em 5" on:click=move |_| sheet.update(|s| s.san = s.san.saturating_sub(5))>"≪"</button>
                                <button type="button" aria-label="Diminuir sanidade em 1" on:click=move |_| sheet.update(|s| s.san = s.san.saturating_sub(1))>"‹"</button>
                                <div class="resource-meter">
                                    <div class="resource-meter-fill" style:width=move || { let s = sheet.get(); let max = if s.san_max > 0 { s.san_max } else { s.san.max(1) }; format!("{}%", (s.san.max(0).min(max) as f64 / max as f64 * 100.0)) }></div>
                                    <span>{move || sheet.get().san.to_string()}</span>
                                    <span class="resource-value-separator">"/"</span>
                                    <span class:resource-max-hidden=move || resource_editing.get()>{move || { let s = sheet.get(); if s.san_max > 0 { s.san_max } else { s.san.max(1) } }}</span>
                                    
                                    <input class="resource-inline-max" type="number" min="0" aria-label="Máximo de sanidade" class:resource-inline-max-visible=move || resource_editing.get() prop:value=move || { let s = sheet.get(); if s.san_max > 0 { s.san_max } else { s.san.max(1) }.to_string() } on:input=move |ev| { if let Ok(v) = event_target_value(&ev).parse::<i32>() { sheet.update(|s| { s.san_max = v.max(0); }); } } />
                                </div>
                                <button type="button" aria-label="Aumentar sanidade em 1" on:click=move |_| sheet.update(|s| s.san = s.san.saturating_add(1))>"›"</button>
                                <button type="button" aria-label="Aumentar sanidade em 5" on:click=move |_| sheet.update(|s| s.san = s.san.saturating_add(5))>"≫"</button>
                            </div>
                        </div>
                        <div class="resource-card resource-pm">
                            <strong>{move || if sheet.get().race == "Pesadelo" { "Sofrimento" } else { "PM" }}</strong>
                            <div class="resource-control" class:resource-low=move || { let s = sheet.get(); let max = if s.pm_max > 0 { s.pm_max } else { s.pm.max(1) }; s.pm <= max / 4 && s.pm <= max } class:resource-overflow=move || { let s = sheet.get(); let max = if s.pm_max > 0 { s.pm_max } else { s.pm.max(1) }; s.pm > max }>
                                <button type="button" aria-label=move || format!("Diminuir {} em 5", if sheet.get().race == "Pesadelo" { "Sofrimento" } else { "PM" }) on:click=move |_| sheet.update(|s| s.pm = s.pm.saturating_sub(5))>"≪"</button>
                                <button type="button" aria-label=move || format!("Diminuir {} em 1", if sheet.get().race == "Pesadelo" { "Sofrimento" } else { "PM" }) on:click=move |_| sheet.update(|s| s.pm = s.pm.saturating_sub(1))>"‹"</button>
                                <div class="resource-meter">
                                    <div class="resource-meter-fill" style:width=move || { let s = sheet.get(); let max = if s.pm_max > 0 { s.pm_max } else { s.pm.max(1) }; format!("{}%", (s.pm.max(0).min(max) as f64 / max as f64 * 100.0)) }></div>
                                    <span>{move || sheet.get().pm.to_string()}</span>
                                    <span class="resource-value-separator">"/"</span>
                                    <span class:resource-max-hidden=move || resource_editing.get()>{move || { let s = sheet.get(); if s.pm_max > 0 { s.pm_max } else { s.pm.max(1) } }}</span>
                                    
                                    <input class="resource-inline-max" type="number" min="0" aria-label=move || if sheet.get().race == "Pesadelo" { "Máximo de Sofrimento" } else { "Máximo de PM" } class:resource-inline-max-visible=move || resource_editing.get() prop:value=move || { let s = sheet.get(); if s.pm_max > 0 { s.pm_max } else { s.pm.max(1) }.to_string() } on:input=move |ev| { if let Ok(v) = event_target_value(&ev).parse::<i32>() { sheet.update(|s| { s.pm_max = v.max(0); }); } } />
                                </div>
                                <button type="button" aria-label=move || format!("Aumentar {} em 1", if sheet.get().race == "Pesadelo" { "Sofrimento" } else { "PM" }) on:click=move |_| sheet.update(|s| s.pm = s.pm.saturating_add(1))>"›"</button>
                                <button type="button" aria-label=move || format!("Aumentar {} em 5", if sheet.get().race == "Pesadelo" { "Sofrimento" } else { "PM" }) on:click=move |_| sheet.update(|s| s.pm = s.pm.saturating_add(5))>"≫"</button>
                            </div>
                        </div>
                    </div>

<section class="survival-section">
                        <Show
                            when=move || viewing_as_master.get()
                            fallback=move || view! {
                                <div class="survival-player-status">
                                    <div
                                        class=move || {
                                            let current_sheet = sheet.get();
                                            let temperature = current_temperature(&current_sheet);
                                            if temperature < 10 {
                                                "survival-player-value survival-temperature-value survival-cold"
                                            } else if temperature > 35 {
                                                "survival-player-value survival-temperature-value survival-hot"
                                            } else {
                                                "survival-player-value survival-temperature-value"
                                            }
                                        }
                                    >
                                        <span class="survival-player-icon" aria-hidden="true">
                                            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round">
                                                <path d="M14 14.7V5a3 3 0 0 0-6 0v9.7a5 5 0 1 0 6 0Z"/>
                                                <path d="M11 11v7"/>
                                            </svg>
                                        </span>
                                        <span class="survival-player-label">"Temperatura"</span>
                                        <strong>{move || { let current_sheet = sheet.get(); format!("{} °C", current_temperature(&current_sheet)) }}</strong>
                                    </div>
                                    <div class="survival-player-value">
                                        <span class="survival-player-icon" aria-hidden="true">
                                            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round">
                                                <path d="M7 3v7M10 3v7M13 3v7M10 10v11"/>
                                                <path d="M7 10h6"/>
                                                <path d="M17 3v18"/>
                                                <path d="M17 3c2 2 3 4 3 7h-3"/>
                                            </svg>
                                        </span>
                                        <span class="survival-player-label">"Fome"</span>
                                        <strong>{move || sheet.get().hunger_state.clone()}</strong>
                                    </div>
                                    <div class="survival-player-value">
                                        <span class="survival-player-icon" aria-hidden="true">
                                            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round">
                                                <path d="M12 3.2c-2.8 4-6 7.2-6 11a6 6 0 0 0 12 0c0-3.8-3.2-7-6-11Z"/>
                                            </svg>
                                        </span>
                                        <span class="survival-player-label">"Sede"</span>
                                        <strong>{move || sheet.get().thirst_state.clone()}</strong>
                                    </div>
                                </div>
                            }
                        >
                            <div class="survival-temperature">
                                <div class="survival-field-heading">
                                    <label>"Temperatura"</label>
                                    <strong>{move || format!("{} °C", master_temperature.get())}</strong>
                                </div>
                                <input
                                    class="survival-temperature-slider"
                                    type="range"
                                    min="-30"
                                    max="50"
                                    step="1"
                                    aria-label="Temperatura em graus Celsius"
                                    prop:value=move || master_temperature.get().to_string()
                                    on:input=move |ev| {
                                        if let Ok(value) = event_target_value(&ev).parse::<i32>() {
                                            let value = value.clamp(-30, 50);
                                            master_temperature.set(value);
                                            sheet.update(|s| s.temperature = value);
                                        }
                                    }
                                    on:change=move |ev| {
                                        if let Ok(value) = event_target_value(&ev).parse::<i32>() {
                                            save_roster_temperature(value.clamp(-30, 50));
                                        }
                                    }
                                />
                                <div class="survival-range-labels"><span>"-30 °C"</span><span>"50 °C"</span></div>
                            </div>
                            <div class="survival-needs">
                                <label>
                                    "Fome"
                                    <select
                                        prop:value=move || sheet.get().hunger_state.clone()
                                        on:change=move |ev| sheet.update(|s| s.hunger_state = event_target_value(&ev))
                                    >
                                        <option value="Cheio">"Cheio"</option>
                                        <option value="Normal">"Normal"</option>
                                        <option value="Fome">"Fome"</option>
                                        <option value="Desnutrição">"Desnutrição"</option>
                                    </select>
                                </label>
                                <label>
                                    "Sede"
                                    <select
                                        prop:value=move || sheet.get().thirst_state.clone()
                                        on:change=move |ev| sheet.update(|s| s.thirst_state = event_target_value(&ev))
                                    >
                                        <option value="Hidratado">"Hidratado"</option>
                                        <option value="Normal">"Normal"</option>
                                        <option value="Sede">"Sede"</option>
                                        <option value="Desidratado">"Desidratado"</option>
                                    </select>
                                </label>
                            </div>
                            <p class="survival-master-hint">"Ajuste os valores e use “Salvar ficha” no rodapé para atualizar a ficha do jogador."</p>
                        </Show>
                    </section>

                    <h2>"Atributos"</h2>
                    <div class="stat-grid">
                        <div class="stat"><strong>"INT"</strong><input aria-label="Atributo INT" type="number" disabled=move || !resource_editing.get() prop:value=move || sheet.get().stats[0].to_string() on:input=move |ev| { if let Ok(v) = event_target_value(&ev).parse::<i32>() { sheet.update(|s| s.stats[0] = v); } } /></div>
                        <div class="stat"><strong>"FIS"</strong><input aria-label="Atributo FIS" type="number" disabled=move || !resource_editing.get() prop:value=move || sheet.get().stats[1].to_string() on:input=move |ev| { if let Ok(v) = event_target_value(&ev).parse::<i32>() { sheet.update(|s| s.stats[1] = v); } } /></div>
                        <div class="stat"><strong>"DOM"</strong><input aria-label="Atributo DOM" type="number" disabled=move || !resource_editing.get() prop:value=move || sheet.get().stats[2].to_string() on:input=move |ev| { if let Ok(v) = event_target_value(&ev).parse::<i32>() { sheet.update(|s| s.stats[2] = v); } } /></div>
                        <div class="stat"><strong>"VEL"</strong><input aria-label="Atributo VEL" type="number" disabled=move || !resource_editing.get() prop:value=move || sheet.get().stats[3].to_string() on:input=move |ev| { if let Ok(v) = event_target_value(&ev).parse::<i32>() { sheet.update(|s| s.stats[3] = v); } } /></div>
                        <div class="stat"><strong>"HAB"</strong><input aria-label="Atributo HAB" type="number" disabled=move || !resource_editing.get() prop:value=move || sheet.get().stats[4].to_string() on:input=move |ev| { if let Ok(v) = event_target_value(&ev).parse::<i32>() { sheet.update(|s| s.stats[4] = v); } } /></div>
                    </div>

                    

                    <section class="test-advantages-section">
                        <h2>"Vantagens"</h2>
                        <p class="hint">"Defina quantas vantagens o personagem possui em cada tipo de teste. uma vantagem equivale a +1d4 no teste."</p>
                        <div class="test-advantages-grid">
                            {move || {
                                const TESTS: [(&str, &str); 16] = [
                                    ("Desviar", "VEL + HAB"),
                                    ("Sobrevivência", "FIS + INT / HAB"),
                                    ("Social", "DOM"),
                                    ("Combate", "FIS + HAB / VEL"),
                                    ("Escapar", "VEL + FIS"),
                                    ("Pontaria", "HAB"),
                                    ("Inventar", "HAB + INT"),
                                    ("Medicina", "DOM + INT"),
                                    ("Investigação", "INT"),
                                    ("Elusão", "HAB"),
                                    ("Capacidade", "FIS"),
                                    ("Acrobacia", "VEL + HAB"),
                                    ("Iniciativa", "VEL"),
                                    ("Percepção", "HAB + DOM"),
                                    ("Resistir", "FIS + DOM"),
                                    ("Dharma", "DOM"),
                                ];
                                TESTS.into_iter().enumerate().map(|(index, (name, formula))| {
                                    let test_name = name.to_string();
                                    view! {
                                        <label class="test-advantage-card">
                                            <span class="test-advantage-name">{test_name}</span>
                                            <span class="test-advantage-formula">{formula}</span>
                                            <input
                                                type="number"
                                                min="0"
                                                step="1"
                                                aria-label=format!("Vantagens em {}", name)
                                                disabled=move || !resource_editing.get()
                                                prop:value=move || sheet.get().test_advantages.get(index).copied().unwrap_or(0).to_string()
                                                on:input=move |ev| {
                                                    if let Ok(value) = event_target_value(&ev).parse::<i32>() {
                                                        sheet.update(|s| {
                                                            if s.test_advantages.len() < 16 {
                                                                s.test_advantages.resize(16, 0);
                                                            }
                                                            s.test_advantages[index] = value.max(0);
                                                        });
                                                    }
                                                }
                                            />
                                        </label>
                                    }
                                }).collect_view()
                            }}
                        </div>
                    </section>



                </Show>

                <Show when=move || tab.get() == 3 && !master_mode.get()>
                    <section class="player-sheets-panel">
                        <div class="player-sheets-heading">
                            <div>
                                <h2>"Fichas"</h2>
                                <p>"Escolha um personagem ou crie uma nova ficha para esta conta."</p>
                            </div>
                            <Show when=move || !viewing_as_master.get()>
                                <button
                                    type="button"
                                    class="player-sheet-create"
                                    disabled=move || saving.get()
                                    on:click=move |_| create_sheet_confirmation_open.set(true)
                                >
                                    <svg viewBox="0 0 24 24" width="17" height="17" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" aria-hidden="true">
                                        <path d="M12 5v14M5 12h14"/>
                                    </svg>
                                    "Criar nova ficha"
                                </button>
                            </Show>
                        </div>
                        <Show when=move || viewing_as_master.get()>
                            <p class="player-sheets-hint">"Visualizando as fichas desta conta em modo Mestre."</p>
                        </Show>
                        <div class="player-sheet-list">
                            {move || {
                                let characters = if viewing_as_master.get() {
                                    let owner_id = viewing_master_owner_id.get();
                                    master_characters.get().into_iter()
                                        .filter(|(character, _)| owner_id.as_deref() == Some(character.user_id.as_str()))
                                        .collect::<Vec<_>>()
                                } else {
                                    player_characters.get()
                                };
                                characters.into_iter().map(|(character, portrait)| {
                                    let target = character.clone();
                                    let card_id = character.id.clone();
                                    let active_badge_id = card_id.clone();
                                    let switch_action = switch_player_character.clone();
                                    let portrait_view = if let Some(url) = portrait {
                                        view! { <img src=url alt="Retrato do personagem"/> }.into_any()
                                    } else {
                                        view! {
                                            <div class="player-sheet-no-portrait">
                                                <svg viewBox="0 0 24 24" width="25" height="25" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                                                    <circle cx="12" cy="8" r="3.5"/>
                                                    <path d="M5 20c.7-3.3 3.3-5 7-5s6.3 1.7 7 5"/>
                                                </svg>
                                            </div>
                                        }.into_any()
                                    };
                                    view! {
                                        <button
                                            type="button"
                                            class="player-sheet-card"
                                            class:active=move || character_id.get() == card_id
                                            disabled=move || saving.get()
                                            on:click=move |_| switch_action.run(target.clone())
                                        >
                                            <div class="player-sheet-portrait">{portrait_view}</div>
                                            <div class="player-sheet-info">
                                                <h3>{character.name.clone()}</h3>
                                                <p>"Ficha vinculada a esta conta"</p>
                                            </div>
                                            <Show when=move || character_id.get() == active_badge_id>
                                                <span class="player-sheet-current">"Em uso"</span>
                                            </Show>
                                            <svg class="player-sheet-chevron" viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                                                <path d="m9 18 6-6-6-6"/>
                                            </svg>
                                        </button>
                                    }
                                }).collect_view()
                            }}
                        </div>
                        <Show when=move || !viewing_as_master.get()>
                            <p class="player-sheets-hint">"Ao trocar de personagem, as alterações da ficha atual são salvas automaticamente."</p>
                        </Show>
                    </section>
                </Show>

                <Show when=move || tab.get() == 1 && !master_mode.get()>
                    <h2>"Habilidades"</h2>
                    <div class="skill-field">
                        <div class="skill-form">
                            <Show when=move || skill_form_open.get()>
                                <input
                                    class="skill-input"
                                    placeholder="Nome da habilidade"
                                    prop:value=move || skill_name.get()
                                    on:input=move |ev| skill_name.set(event_target_value(&ev))
                                />
                                <div class="skill-description-row">
                                    <textarea
                                        class="skill-input skill-description-input"
                                        rows="3"
                                        placeholder="Descrição"
                                        prop:value=move || skill_description.get()
                                        on:input=move |ev| skill_description.set(event_target_value(&ev))
                                    ></textarea>
                                </div>
                            </Show>
                        </div>
                        <button type="button" class="skill-add" on:click=submit_skill>
                            {move || if skill_form_open.get() { "Salvar" } else { "Adicionar" }}
                        </button>
                        <div
                            class="skill-list"
                            on:dragover=|ev: web_sys::DragEvent| ev.prevent_default()
                            on:drop=move |ev: web_sys::DragEvent| drop_skill_outside_folder(ev)
                        >{render_skill_list}</div>
                    </div>



                    <conditions::Glossary sheet=sheet condition_search=condition_search />

                </Show>

                <Show when=move || tab.get() == 2 && !master_mode.get()>
                    <div class="notes-inventory-layout">
                        <div class="notes-panel">
                            <h2>"Anotações"</h2>
                            <p class="hint">"Escreva.."</p>
                            <textarea class="notes" rows="24" placeholder="Escreva aqui..." prop:value=move || sheet.get().notes.clone() on:input=move |ev| sheet.update(|s| s.notes = event_target_value(&ev))></textarea>
                        </div>
                        <inventory::Inventory sheet=sheet selected_theme=selected_theme />
                    </div>
                </Show>
            </section>

            <Show when=move || create_sheet_confirmation_open.get() && !master_mode.get() && !viewing_as_master.get()>
                <div
                    class="inventory-confirm-backdrop"
                    role="presentation"
                    on:click=move |_| create_sheet_confirmation_open.set(false)
                >
                    <div
                        class="inventory-confirm-dialog"
                        role="alertdialog"
                        aria-modal="true"
                        aria-labelledby="player-sheet-confirm-title"
                        aria-describedby="player-sheet-confirm-message"
                        on:click=|ev: web_sys::MouseEvent| ev.stop_propagation()
                    >
                        <h3 id="player-sheet-confirm-title">"Criar nova ficha?"</h3>
                        <p id="player-sheet-confirm-message">
                            "Uma nova ficha será criada nesta conta. A ficha atual será salva antes da criação."
                        </p>
                        <div class="inventory-confirm-actions">
                            <button
                                type="button"
                                class="inventory-confirm-no"
                                on:click=move |_| create_sheet_confirmation_open.set(false)
                            >"Cancelar"</button>
                            <button
                                type="button"
                                class="player-sheet-confirm-yes"
                                disabled=move || saving.get()
                                on:click=move |_| {
                                    create_sheet_confirmation_open.set(false);
                                    create_player_character.run(());
                                }
                            >"Criar ficha"</button>
                        </div>
                    </div>
                </div>
            </Show>

            <Show when=move || turn_popup_open.get() && !master_mode.get()>
                <div class="turn-notification-backdrop" role="dialog" aria-modal="true" aria-label="Aviso de turno">
                    <div class="turn-notification">
                        <h2>"É a sua vez!"</h2>
                        <p>"Seu personagem está na vez de agir."</p>
                        {move || turn_popup_participant.get().map(|participant| {
                            let popup_conditions = if participant.conditions.is_empty() {
                                if participant.condition_name.is_empty() {
                                    Vec::new()
                                } else {
                                    vec![cloud::CombatCondition {
                                        name: participant.condition_name.clone(),
                                        description: participant.condition_description.clone(),
                                    }]
                                }
                            } else {
                                participant.conditions.clone()
                            };
                            let popup_notes = participant.notes.clone();

                            view! {
                                <>
                                    {if !popup_notes.trim().is_empty() {
                                        view! {
                                            <section class="turn-popup-notes">
                                                <div class="turn-popup-notes-heading">
                                                    <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                                                        <path d="M7 3.75h8l4 4V20a1 1 0 0 1-1 1H7a2 2 0 0 1-2-2V5.75a2 2 0 0 1 2-2Z"/>
                                                        <path d="M15 3.75v4h4M8.5 12h7M8.5 15.5h7"/>
                                                    </svg>
                                                    <strong>"Observações do Mestre"</strong>
                                                </div>
                                                <p>{popup_notes.clone()}</p>
                                            </section>
                                        }.into_any()
                                    } else {
                                        view! { <></> }.into_any()
                                    }}
                                    {popup_conditions.into_iter().map(|condition| view! {
                                        <section class="turn-popup-condition">
                                            <strong>{format!("Condição: {}", condition.name)}</strong>
                                            <p>{condition.description}</p>
                                        </section>
                                    }).collect_view()}
                                </>
                            }
                        })}
                        <button type="button" on:click=move |_| turn_popup_open.set(false)>"Entendi"</button>
                    </div>
                </div>
            </Show>

            <div class="theme-controls">
                <Show when=move || theme_picker_open.get()>
                    <section class="theme-picker" role="dialog" aria-label="Escolher tema de cores">
                        <div class="theme-picker-heading">
                            <span>"Paleta de cores"</span>
                            <button type="button" class="theme-picker-close" aria-label="Fechar seletor de tema" on:click=move |_| theme_picker_open.set(false)>
                                <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" aria-hidden="true"><path d="m6 6 12 12M18 6 6 18"/></svg>
                            </button>
                        </div>
                        <div class="theme-options">
                            <button type="button" class="theme-option" class:active=move || selected_theme.get() == "green" on:click=move |_| { selected_theme.set("green".to_string()); theme_picker_open.set(false); }>
                                <span class="theme-swatch theme-swatch-green"></span><span>"Verde"</span>
                                <Show when=move || selected_theme.get() == "green"><span class="theme-check">"✓"</span></Show>
                            </button>
                            <button type="button" class="theme-option" class:active=move || selected_theme.get() == "blue" on:click=move |_| { selected_theme.set("blue".to_string()); theme_picker_open.set(false); }>
                                <span class="theme-swatch theme-swatch-blue"></span><span>"Azul"</span>
                                <Show when=move || selected_theme.get() == "blue"><span class="theme-check">"✓"</span></Show>
                            </button>
                            <button type="button" class="theme-option" class:active=move || selected_theme.get() == "red" on:click=move |_| { selected_theme.set("red".to_string()); theme_picker_open.set(false); }>
                                <span class="theme-swatch theme-swatch-red"></span><span>"Vermelho"</span>
                                <Show when=move || selected_theme.get() == "red"><span class="theme-check">"✓"</span></Show>
                            </button>
                            <button type="button" class="theme-option" class:active=move || selected_theme.get() == "yellow" on:click=move |_| { selected_theme.set("yellow".to_string()); theme_picker_open.set(false); }>
                                <span class="theme-swatch theme-swatch-yellow"></span><span>"Amarelo"</span>
                                <Show when=move || selected_theme.get() == "yellow"><span class="theme-check">"✓"</span></Show>
                            </button>
                            <button type="button" class="theme-option" class:active=move || selected_theme.get() == "purple" on:click=move |_| { selected_theme.set("purple".to_string()); theme_picker_open.set(false); }>
                                <span class="theme-swatch theme-swatch-purple"></span><span>"Roxo"</span>
                                <Show when=move || selected_theme.get() == "purple"><span class="theme-check">"✓"</span></Show>
                            </button>
                            <button type="button" class="theme-option" class:active=move || selected_theme.get() == "mono" on:click=move |_| { selected_theme.set("mono".to_string()); theme_picker_open.set(false); }>
                                <span class="theme-swatch theme-swatch-mono"></span><span>"Monocromático"</span>
                                <Show when=move || selected_theme.get() == "mono"><span class="theme-check">"✓"</span></Show>
                            </button>
                        </div>
                    </section>
                </Show>
                <button type="button" class="theme-toggle" aria-label="Personalizar tema de cores" title="Personalizar tema" on:click=move |_| theme_picker_open.update(|open| *open = !*open)>
                    <svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                        <path d="M20.2 15.1A8.5 8.5 0 0 1 8.9 3.8 8.7 8.7 0 1 0 20.2 15.1Z"/>
                        <path d="M16.5 3.5v3M15 5h3"/>
                    </svg>
                </button>
            </div>

            <footer class="account-footer">
                <div class="account-footer-actions">
                    <div class="account-footer-left">
                    <Show when=move || tab.get() == 0 && !resource_editing.get()>
                        <button
                            type="button"
                            class="resource-edit"
                            disabled=move || saving.get()
                            on:click=move |_| {
                                sheet.update(|s| {
                                    if s.pv_max <= 0 { s.pv_max = s.pv; }
                                    if s.san_max <= 0 { s.san_max = s.san; }
                                    if s.pm_max <= 0 { s.pm_max = s.pm; }
                                });
                                resource_editing.set(true);
                                save_status.set("Edite os valores máximos e os atributos e clique em Salvar ficha.".to_string());
                            }
                        >
                            "Editar atributos"
                        </button>
                    </Show>
                    <Show when=move || viewing_as_master.get()>
                        <button type="button" class="resource-edit" on:click=move |_| {
                            restore_own_sheet();
                            master_mode.set(true);
                            tab.set(3);
                            load_master_roster();
                            save_status.set("Retornou ao painel do Mestre.".to_string());
                        }>"Voltar ao Mestre"</button>
                    </Show>
                    </div>

                    <div class="account-footer-right">
                    <Show when=move || master_mode.get() && is_master && (tab.get() == 5 || tab.get() == 6)>
                        <button type="button" class="resource-edit" disabled=move || combat_cards_saving.get()
                            on:click=move |_| save_master_workspace()>
                            {move || if combat_cards_saving.get() { "Salvando..." } else { "Salvar ficha" }}
                        </button>
                    </Show>
                    <Show when=move || !master_mode.get()>
                    <button
                        type="button"
                        class="resource-edit"
                        disabled=move || saving.get()
                        on:click=move |_| {
                            let current_sheet = sheet.get();
                            let current_session = session.get();
                            let current_id = character_id.get();
                            let name = current_sheet.name.clone();
                            let data = match serde_json::to_value(&current_sheet) {
                                Ok(value) => value,
                                Err(error) => { save_status.set(format!("Erro: {}", error)); return; }
                            };
                            saving.set(true);
                            save_status.set("Salvando...".to_string());
                            spawn_local(async move {
                                let result = if viewing_as_master.get_untracked() {
                                    cloud::update_character_as_master(&current_session, &current_id, &name, current_sheet.portrait_path.as_deref(), data).await
                                } else {
                                    cloud::update_character(&current_session, &current_id, &name, current_sheet.portrait_path.as_deref(), data).await
                                };
                                match result {
                                    Ok(()) => {
                                        save_status.set("Ficha salva na nuvem.".to_string());
                                        resource_editing.set(false);
                                    }
                                    Err(error) => save_status.set(format!("Erro ao salvar: {}", error)),
                                }
                                saving.set(false);
                            });
                        }
                    >
                        {move || if saving.get() { "Salvando..." } else { "Salvar" }}
                    </button>
                    </Show>

                    <button
                        type="button"
                        class="resource-edit"
                        on:click=move |_| on_logout.run(())
                    >
                        "Sair da conta"
                    </button>
                    </div>
                </div>
                <span>{move || save_status.get()}</span>
            </footer>
        </main>
    }
}

#[component]
fn App() -> impl IntoView {
    let account = RwSignal::new(None::<(auth::AuthSession, Sheet, String, Vec<(cloud::CloudCharacter, Option<String>)>)>);
    let loading = RwSignal::new(true);
    let busy = RwSignal::new(false);
    let register_mode = RwSignal::new(false);
    let username = RwSignal::new(String::new());
    let password = RwSignal::new(String::new());
    let error_message = RwSignal::new(String::new());

    Effect::new(move |_| {
        spawn_local(async move {
            if auth::load_session().is_some() {
                let mut last_error = String::new();
                let mut recovered = false;
                // Mobile browsers can resume while the network is still reconnecting.
                // Retry the complete startup sequence instead of leaving a half-loaded app.
                for attempt in 0..3 {
                    let result = async {
                        let session = auth::refresh_session().await?;
                        prepare_account(session).await
                    }.await;
                    match result {
                        Ok(data) => {
                            account.set(Some(data));
                            recovered = true;
                            break;
                        }
                        Err(error) => {
                            last_error = error;
                            if attempt < 2 {
                                TimeoutFuture::new(900 * (attempt + 1)).await;
                            }
                        }
                    }
                }
                if !recovered {
                    error_message.set(format!(
                        "Não foi possível recuperar sua sessão após algumas tentativas. Sua sessão foi preservada; atualize a página ou tente novamente. Detalhes: {}",
                        last_error
                    ));
                }
            }
            loading.set(false);
        });
    });

    let submit_auth = move |_| {
        if busy.get_untracked() { return; }
        let user = username.get_untracked();
        let pass = password.get_untracked();
        let registering = register_mode.get_untracked();
        busy.set(true);
        error_message.set(String::new());

        spawn_local(async move {
            let result = if registering { auth::register(&user, &pass).await } else { auth::login(&user, &pass).await };
            match result {
                Ok(session) => match prepare_account(session).await {
                    Ok(data) => account.set(Some(data)),
                    Err(error) => error_message.set(error),
                },
                Err(error) => error_message.set(error),
            }
            busy.set(false);
        });
    };

    let logout = Callback::new(move |_| {
        spawn_local(async move {
            let _ = auth::logout().await;
            account.set(None);
            username.set(String::new());
            password.set(String::new());
            error_message.set(String::new());
        });
    });

    view! {
        <Show
            when=move || !loading.get()
            fallback=|| view! { <main class="auth-screen"><p>"Carregando..."</p></main> }
        >
            {move || match account.get() {
                Some((session, initial_sheet, character_id, initial_player_characters)) => view! {
                    <SheetApp initial_sheet=initial_sheet session=session character_id=character_id initial_player_characters=initial_player_characters on_logout=logout />
                }.into_any(),
                None => view! {
                    <main class="auth-screen">
                        <section class="auth-card">
                            <img class="site-logo auth-logo" src="logo.png" alt="SAMSARA" />
                            <p>"Character Sheet Manager"</p>
                            <h2>{move || if register_mode.get() { "Criar conta" } else { "Entrar" }}</h2>
                            <label>
                                "Nome de usuário"
                                <input type="text" placeholder="Seu usuário" autocomplete="username" prop:value=move || username.get() on:input=move |ev| username.set(event_target_value(&ev)) />
                            </label>
                            <label>
                                "Senha"
                                <input type="password" placeholder="Sua senha" autocomplete=move || if register_mode.get() { "new-password" } else { "current-password" } prop:value=move || password.get() on:input=move |ev| password.set(event_target_value(&ev)) />
                            </label>
                            <p class="auth-error">{move || error_message.get()}</p>
                            <button type="button" disabled=move || busy.get() on:click=submit_auth>
                                {move || if busy.get() { "Aguarde..." } else if register_mode.get() { "Cadastrar" } else { "Entrar" }}
                            </button>
                            <button type="button" class="auth-switch" on:click=move |_| {
                                register_mode.update(|v| *v = !*v);
                                error_message.set(String::new());
                            }>
                                {move || if register_mode.get() { "Já tenho uma conta" } else { "Criar uma conta" }}
                            </button>
                        </section>
                    </main>
                }.into_any(),
            }}
        </Show>
    }
}

fn main() {
    mount_to_body(App);
}