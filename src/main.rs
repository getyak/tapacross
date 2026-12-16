mod agent;
mod apps;
mod context;
mod effect;
mod engine;
mod frames;
mod intent;
mod live;
mod mac;
use frames::panel;
mod phone;
mod scene;
mod timing;
mod transition;
mod video;
mod web;
mod workspace;
use anyhow::{Result, ensure};
#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    ensure!(!args.is_empty(), "velotap <command>... | voice clip.wav...");
    let e = engine::Engine::attach()?;
    if args[0] == "serve" {
        return web::serve(e).await;
    }

    let voice = args[0] == "voice";
    for a in &args[voice as usize..] {
        let result = if voice {
            e.run(String::new(), Some(std::fs::read(a)?)).await
        } else {
            e.run(a.clone(), None).await
        };
        println!("{}", result?);
    }
    Ok(())
}
