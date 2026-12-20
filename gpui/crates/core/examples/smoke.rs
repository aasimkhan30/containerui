//! Lists what each configured engine has, as a quick check that connections work.
//! Run with `cargo run -p containerui-core --example smoke`.

use containerui_core::{api, engine::connect, settings::Settings};

fn main() {
    let settings = Settings::load();
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        for cfg in settings.enabled_engines() {
            print!("{} ({}): ", cfg.name, cfg.summary());
            let Ok(d) = connect(cfg) else {
                println!("can't connect");
                continue;
            };
            if !api::ping(&d).await {
                println!("not reachable{}", cfg.diagnose().await.map(|w| format!(" — {w}")).unwrap_or_default());
                continue;
            }
            let d = d.clone().negotiate_version().await.unwrap_or(d);
            let info = api::engine_info(&d).await.unwrap();
            let containers = api::list_containers(&d).await.unwrap();
            let images = api::list_images(&d).await.unwrap();
            let volumes = api::list_volumes(&d).await.unwrap();
            let networks = api::list_networks(&d).await.unwrap();
            println!(
                "{} (API {}), {} containers, {} images, {} volumes, {} networks",
                info.version,
                info.api_version,
                containers.len(),
                images.len(),
                volumes.len(),
                networks.len()
            );
            for c in &containers {
                println!("   {:<24} {:<14} {:<22} {}", c.name, c.state_label(), containers_ports(c), c.compose_project().unwrap_or("-"));
            }
        }
    });
}

fn containers_ports(c: &containerui_core::model::Container) -> String {
    containerui_core::model::ports_label(&c.ports)
}
