use leptos::prelude::*;

#[component]
pub(crate) fn MasterInfo(notes: RwSignal<String>) -> impl IntoView {
    view! {
        <section class="master-info-dashboard">
            <h2>"Info"</h2>
            <div class="master-info-notes">
                <h3>"Anotações do Mestre"</h3>
                <textarea rows="12" placeholder="Anotações gerais da campanha..." prop:value=move || notes.get()
                    on:input=move |ev| notes.set(event_target_value(&ev))
                ></textarea>
            </div>
            <section class="master-tests-reference">
                <h3>"Tipos de testes"</h3>
                <div class="master-tests-grid">
                    {[
                        ("Desviar","VEL + HAB"),("Sobrevivência","FIS + INT / HAB"),("Social","DOM"),
                        ("Combate","FIS + HAB / VEL"),("Escapar","VEL + FIS"),("Pontaria","HAB"),
                        ("Inventar","HAB + INT"),("Medicina","DOM + INT"),("Investigação","INT"),
                        ("Elusão","HAB"),("Capacidade","FIS"),("Acrobacia","VEL + HAB"),
                        ("Iniciativa","VEL"),("Percepção","HAB + DOM"),("Resistir","FIS + DOM"),("Dharma","DOM")
                    ].into_iter().map(|(name, formula)| view! {
                        <article class="master-test-reference-card"><strong>{name}</strong><span>{formula}</span></article>
                    }).collect_view()}
                </div>
            </section>
        </section>
    }
}
