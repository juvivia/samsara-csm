use leptos::prelude::*;

use crate::{default_conditions, Sheet};

#[component]
pub(crate) fn Glossary(
    sheet: RwSignal<Sheet>,
    condition_search: RwSignal<String>,
) -> impl IntoView {
    view! {
        <section class="conditions-section">
            <div class="conditions-heading">
                <h2>"Condições"</h2>
            </div>
            <input
                class="conditions-search"
                type="search"
                placeholder="Pesquisar condição..."
                aria-label="Pesquisar condição"
                prop:value=move || condition_search.get()
                on:input=move |ev| condition_search.set(event_target_value(&ev))
            />
            <div class="conditions-list" aria-label="Glossário de condições">
                {move || {
                    let current_sheet = sheet.get();
                    let query = condition_search.get().trim().to_lowercase();
                    let mut items = default_conditions();
                    for condition in current_sheet.conditions.iter().cloned() {
                        if !items.iter().any(|existing| existing.name.eq_ignore_ascii_case(&condition.name)) {
                            items.push(condition);
                        }
                    }
                    items.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
                    items.into_iter()
                        .filter(|condition| query.is_empty()
                            || condition.name.to_lowercase().contains(&query)
                            || condition.description.to_lowercase().contains(&query))
                        .map(|condition| view! {
                            <details class="condition-entry">
                                <summary>{condition.name}</summary>
                                <p>{condition.description}</p>
                            </details>
                        }).collect_view()
                }}
            </div>
        </section>
    }
}
