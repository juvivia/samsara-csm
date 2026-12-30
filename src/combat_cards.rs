use leptos::prelude::*;
use wasm_bindgen_futures::spawn_local;

use crate::{auth, cloud};

#[component]
pub(crate) fn CombatCards(
    cards: RwSignal<Vec<cloud::CombatSheetCard>>,
    card_name: RwSignal<String>,
    pv: RwSignal<i32>,
    pv_max: RwSignal<i32>,
    pm: RwSignal<i32>,
    pm_max: RwSignal<i32>,
    stats: RwSignal<[i32; 5]>,
    form_open: RwSignal<bool>,
    loading: RwSignal<bool>,
    saving: RwSignal<bool>,
    error: RwSignal<String>,
    session: RwSignal<auth::AuthSession>,
) -> impl IntoView {
    view! {
        <section class="master-combat-sheets">
            <h2>"Combate"</h2>
            <button type="button" class="resource-edit combat-add-button" disabled=move || saving.get() on:click=move |_| {
                form_open.update(|open| *open = !*open);
                card_name.set(String::new()); stats.set([0;5]);
                pv.set(10); pv_max.set(10);
                pm.set(5); pm_max.set(5);
            }>{move || if form_open.get() { "Cancelar" } else { "Adicionar" }}</button>
            <Show when=move || form_open.get()>
                <form class="combat-card-editor" on:submit=move |ev| {
                    ev.prevent_default();
                    let name=card_name.get().trim().to_string();
                    if name.is_empty() { error.set("Informe um nome para a ficha.".into()); return; }
                    cards.update(|items| items.push(cloud::CombatSheetCard {
                        id:String::new(), name, stats:stats.get(),
                        pv:pv.get(), pv_max:pv_max.get(),
                        pm:pm.get(), pm_max:pm_max.get(),
                    }));
                    form_open.set(false); error.set(String::new());
                }>
                    <h3>"Nova ficha"</h3>
                    <label>"Nome"<input required placeholder="Nome da criatura ou personagem" prop:value=move || card_name.get() on:input=move |ev| card_name.set(event_target_value(&ev)) /></label>
                    <div class="combat-card-stats">
                        {["INT","FIS","DOM","VEL","HAB"].into_iter().enumerate().map(|(index,label)| view! {
                            <label>{label}<input type="number" prop:value=move || stats.get()[index].to_string()
                                on:input=move |ev| { if let Ok(v)=event_target_value(&ev).parse::<i32>() { stats.update(|stats| stats[index]=v); } } /></label>
                        }).collect_view()}
                    </div>
                    <div class="combat-card-form-resources">
                        <div class="combat-resource-edit">
                            <strong>"PV"</strong>
                            <div class="resource-control">
                                <button type="button" aria-label="Diminuir PV em 5" on:click=move |_| pv.update(|v| *v=(*v-5).max(0))>"≪"</button>
                                <button type="button" aria-label="Diminuir PV" on:click=move |_| pv.update(|v| *v=(*v-1).max(0))>"‹"</button>
                                <div class="resource-meter">
                                    <div class="resource-meter-fill" style:width=move || { let max=pv_max.get(); let current=pv.get(); format!("{}%",if max>0 { current.max(0).min(max) as f64/max as f64*100.0 } else { 0.0 }) }></div>
                                    <span>{move || pv.get().to_string()}</span><span class="resource-value-separator">"/"</span>
                                    <input class="combat-resource-max" type="number" min="0" aria-label="PV máximo" prop:value=move || pv_max.get().to_string()
                                        on:input=move |ev| { if let Ok(v)=event_target_value(&ev).parse::<i32>() { pv_max.set(v.max(0)); } } />
                                </div>
                                <button type="button" aria-label="Aumentar PV" on:click=move |_| pv.update(|v| *v=v.saturating_add(1))>"›"</button>
                                <button type="button" aria-label="Aumentar PV em 5" on:click=move |_| pv.update(|v| *v=v.saturating_add(5))>"≫"</button>
                            </div>
                        </div>
                        <div class="combat-resource-edit">
                            <strong>"PM"</strong>
                            <div class="resource-control">
                                <button type="button" aria-label="Diminuir PM em 5" on:click=move |_| pm.update(|v| *v=(*v-5).max(0))>"≪"</button>
                                <button type="button" aria-label="Diminuir PM" on:click=move |_| pm.update(|v| *v=(*v-1).max(0))>"‹"</button>
                                <div class="resource-meter">
                                    <div class="resource-meter-fill" style:width=move || { let max=pm_max.get(); let current=pm.get(); format!("{}%",if max>0 { current.max(0).min(max) as f64/max as f64*100.0 } else { 0.0 }) }></div>
                                    <span>{move || pm.get().to_string()}</span><span class="resource-value-separator">"/"</span>
                                    <input class="combat-resource-max" type="number" min="0" aria-label="PM máximo" prop:value=move || pm_max.get().to_string()
                                        on:input=move |ev| { if let Ok(v)=event_target_value(&ev).parse::<i32>() { pm_max.set(v.max(0)); } } />
                                </div>
                                <button type="button" aria-label="Aumentar PM" on:click=move |_| pm.update(|v| *v=v.saturating_add(1))>"›"</button>
                                <button type="button" aria-label="Aumentar PM em 5" on:click=move |_| pm.update(|v| *v=v.saturating_add(5))>"≫"</button>
                            </div>
                        </div>
                    </div>
                    <button type="submit" disabled=move || saving.get()>"Criar ficha"</button>
                </form>
            </Show>
            <Show when=move || !error.get().is_empty()><p class="auth-error">{move || error.get()}</p></Show>
            <Show when=move || loading.get()><p>"Carregando fichas..."</p></Show>
            <div class="combat-cards-grid">
                {move || cards.get().into_iter().enumerate().map(|(idx,card)| {
                    let remove_id=card.id.clone();
                    view! {
                        <article class="combat-mini-card">
                            <input class="combat-card-title-input" aria-label="Nome da ficha" prop:value=card.name.clone()
                                on:input=move |ev| { let value=event_target_value(&ev); cards.update(|items| if let Some(item)=items.get_mut(idx) { item.name=value; }); } />
                            <div class="combat-mini-stats">
                                {["INT","FIS","DOM","VEL","HAB"].into_iter().enumerate().map(move |(stat_idx,label)| view! {
                                    <label><strong>{label}</strong><input type="number" aria-label=label
                                        prop:value=move || cards.get().get(idx).map(|c| c.stats[stat_idx].to_string()).unwrap_or_default()
                                        on:input=move |ev| { if let Ok(v)=event_target_value(&ev).parse::<i32>() { cards.update(|items| if let Some(c)=items.get_mut(idx) { c.stats[stat_idx]=v; }); } } /></label>
                                }).collect_view()}
                            </div>
                            <div class="combat-resource-edit">
                                <strong>"PV"</strong>
                                <div class="resource-control" class:resource-low=move || cards.get().get(idx).map(|c| c.pv_max>0 && c.pv<=c.pv_max/4).unwrap_or(false)
                                    class:resource-overflow=move || cards.get().get(idx).map(|c| c.pv_max>0 && c.pv>c.pv_max).unwrap_or(false)>
                                    <button type="button" on:click=move |_| cards.update(|items| if let Some(c)=items.get_mut(idx) { c.pv=(c.pv-5).max(0); })>"≪"</button>
                                    <button type="button" on:click=move |_| cards.update(|items| if let Some(c)=items.get_mut(idx) { c.pv=(c.pv-1).max(0); })>"‹"</button>
                                    <div class="resource-meter">
                                        <div class="resource-meter-fill" style:width=move || cards.get().get(idx).map(|c| format!("{}%",if c.pv_max>0 {c.pv.max(0).min(c.pv_max) as f64/c.pv_max as f64*100.0} else {0.0})).unwrap_or_default()></div>
                                        <span>{move || cards.get().get(idx).map(|c| c.pv.to_string()).unwrap_or_default()}</span><span class="resource-value-separator">"/"</span>
                                        <input class="combat-resource-max" type="number" min="0" aria-label="PV máximo" prop:value=move || cards.get().get(idx).map(|c| c.pv_max.to_string()).unwrap_or_default()
                                            on:input=move |ev| { if let Ok(v)=event_target_value(&ev).parse::<i32>() { cards.update(|items| if let Some(c)=items.get_mut(idx) { c.pv_max=v.max(0); }); } } />
                                    </div>
                                    <button type="button" on:click=move |_| cards.update(|items| if let Some(c)=items.get_mut(idx) { c.pv=c.pv.saturating_add(1); })>"›"</button>
                                    <button type="button" on:click=move |_| cards.update(|items| if let Some(c)=items.get_mut(idx) { c.pv=c.pv.saturating_add(5); })>"≫"</button>
                                </div>
                                <strong>"PM"</strong>
                                <div class="resource-control" class:resource-low=move || cards.get().get(idx).map(|c| c.pm_max>0 && c.pm<=c.pm_max/4).unwrap_or(false)
                                    class:resource-overflow=move || cards.get().get(idx).map(|c| c.pm_max>0 && c.pm>c.pm_max).unwrap_or(false)>
                                    <button type="button" on:click=move |_| cards.update(|items| if let Some(c)=items.get_mut(idx) { c.pm=(c.pm-5).max(0); })>"≪"</button>
                                    <button type="button" on:click=move |_| cards.update(|items| if let Some(c)=items.get_mut(idx) { c.pm=(c.pm-1).max(0); })>"‹"</button>
                                    <div class="resource-meter">
                                        <div class="resource-meter-fill" style:width=move || cards.get().get(idx).map(|c| format!("{}%",if c.pm_max>0 {c.pm.max(0).min(c.pm_max) as f64/c.pm_max as f64*100.0} else {0.0})).unwrap_or_default()></div>
                                        <span>{move || cards.get().get(idx).map(|c| c.pm.to_string()).unwrap_or_default()}</span><span class="resource-value-separator">"/"</span>
                                        <input class="combat-resource-max" type="number" min="0" aria-label="PM máximo" prop:value=move || cards.get().get(idx).map(|c| c.pm_max.to_string()).unwrap_or_default()
                                            on:input=move |ev| { if let Ok(v)=event_target_value(&ev).parse::<i32>() { cards.update(|items| if let Some(c)=items.get_mut(idx) { c.pm_max=v.max(0); }); } } />
                                    </div>
                                    <button type="button" on:click=move |_| cards.update(|items| if let Some(c)=items.get_mut(idx) { c.pm=c.pm.saturating_add(1); })>"›"</button>
                                    <button type="button" on:click=move |_| cards.update(|items| if let Some(c)=items.get_mut(idx) { c.pm=c.pm.saturating_add(5); })>"≫"</button>
                                </div>
                            </div>
                            <button type="button" class="inventory-icon-button inventory-delete-icon master-delete-icon" aria-label="Excluir ficha de combate" title="Excluir ficha de combate" disabled=move || saving.get() on:click=move |_| {
                                let id=remove_id.clone();
                                if id.is_empty() { cards.update(|items| { if idx<items.len() { items.remove(idx); } }); }
                                else {
                                    let current_session=session.get();
                                    spawn_local(async move {
                                        match cloud::delete_combat_card(&current_session,&id).await {
                                            Ok(())=>cards.update(|items|items.retain(|item|item.id!=id)),
                                            Err(message)=>error.set(message),
                                        }
                                    });
                                }
                            }><svg viewBox="0 0 24 24" width="17" height="17" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                                    <path d="M3 6h18"/>
                                    <path d="M8 6V4h8v2"/>
                                    <path d="m19 6-1 14H6L5 6"/>
                                    <path d="M10 11v5M14 11v5"/>
                                </svg></button>
                        </article>
                    }
                }).collect_view()}
            </div>
            <Show when=move || !loading.get() && cards.get().is_empty() && !form_open.get()>
                <p class="hint">"Nenhuma ficha de combate criada. Clique em Adicionar para começar."</p>
            </Show>
        </section>
    }
}
