//! Embedded HTML for the browser chrome (tab strip + toolbar) and the
//! start page. Both are rendered by the same Chromium engine (WebView2)
//! that renders web pages; the chrome talks to Rust over wry IPC.

/// Script injected into every web page. It reports SPA URL changes and
/// browser shortcuts to Rust. Messages carry a per-tab token that page
/// scripts cannot guess, so a site cannot spoof chrome commands through
/// `window.ipc`.
pub fn content_init_script(token: &str) -> String {
    format!(
        r#"(() => {{
  // Capture the real postMessage before page scripts run, so a site
  // cannot overwrite window.ipc.postMessage and steal the token.
  const post = window.ipc && window.ipc.postMessage
    ? window.ipc.postMessage.bind(window.ipc) : null;
  const send = (m) => {{ try {{ if (post) post("{token}:" + m); }} catch (e) {{}} }};
  // Only the start page (a local document) gets the hook, even in a
  // tab that began on a website. Rust re-checks the tab URL.
  if (location.href === "about:blank")
    window.__museSearch = (q) => send("search:" + q);
  addEventListener("fullscreenchange", (e) => {{ if (!e.isTrusted) return;
    send("shortcut:" + (document.fullscreenElement ? "fullscreen-on" : "fullscreen-off"));
  }});
  let chromeShown = false;
  addEventListener("mousemove", (e) => {{ if (!e.isTrusted) return;
    if (e.clientY <= 4 && !chromeShown) {{ chromeShown = true; send("shortcut:reveal-chrome"); }}
    else if (e.clientY > 160 && chromeShown) {{ chromeShown = false; send("shortcut:hide-chrome"); }}
  }}, true);
  addEventListener("keydown", (e) => {{ if (!e.isTrusted) return;
    const mod = e.ctrlKey || e.metaKey;
    const key = (e.key || "").toLowerCase();
    let action = null;
    if (mod && e.shiftKey && key === "t") action = "reopen-tab";
    else if (mod && key === "t") action = "new-tab";
    else if (mod && key === "w") action = "close-tab";
    else if (mod && key === "l") action = "focus-address";
    else if (mod && key === "r") action = "reload";
    else if (mod && key === "f") action = "find";
    else if (mod && key === "d") action = "favorite";
    else if (mod && key === "p") action = "print";
    else if (mod && key === "tab") action = e.shiftKey ? "prev-tab" : "next-tab";
    else if (mod && (key === "+" || key === "=")) action = "zoom-in";
    else if (mod && key === "-") action = "zoom-out";
    else if (mod && key === "0") action = "zoom-reset";
    else if (e.altKey && key === "arrowleft") action = "back";
    else if (e.altKey && key === "arrowright") action = "forward";
    else if (key === "f5") action = "reload";
    else if (key === "f12") action = "devtools";
    else if (key === "f11") action = "fullscreen";
    else if (key === "escape" && document.fullscreenElement) action = "fullscreen-off";
    else if (mod && e.shiftKey && key === "b") action = "toggle-bookmarks-bar";
    else if (e.altKey && e.shiftKey && key === "d") action = "duplicate-tab";
    else if (mod && key === "o") action = "open-file";
    else if (mod && e.shiftKey && key === "n") action = "incognito";
    else if (mod && key === "n") action = "new-window";
    else if (mod && key === "j") action = "downloads";
    else if (mod && key === "h") action = "history-panel";
    else if (mod && key === "s") action = "save-page";
    else if (mod && key === "u") action = "view-source";
    if (action) {{ e.preventDefault(); e.stopPropagation(); send("shortcut:" + action); }}
  }}, true);
}})();"#
    )
}

pub const HOME_HTML: &str = r##"<!doctype html>
<html lang="pt-BR"><head><meta charset="utf-8">
<title>Nova guia</title>
<style>
  * { box-sizing: border-box; margin: 0; font-family: "Segoe UI", system-ui, sans-serif; }
  body { min-height: 100vh; color: #eceef4; display: flex; flex-direction: column;
         align-items: center; justify-content: center; gap: 34px; padding: 40px 20px;
         background: radial-gradient(900px 500px at 50% -10%, #3b2d6e 0%, transparent 60%),
                     radial-gradient(700px 420px at 85% 110%, #0e4d4a 0%, transparent 55%),
                     #14151a; }
  .logo { display: flex; align-items: center; gap: 14px; }
  .mark { width: 54px; height: 54px; border-radius: 16px; display: grid; place-items: center;
          font-size: 30px; font-weight: 800; color: #fff;
          background: linear-gradient(135deg, #7c5cff, #00c2a8);
          box-shadow: 0 12px 32px rgba(124,92,255,.45); }
  h1 { font-size: 34px; font-weight: 700; letter-spacing: -.5px; }
  h1 span { color: #a78bfa; }
  form { width: min(620px, 92vw); }
  input { width: 100%; padding: 16px 22px; font-size: 17px; color: #eceef4;
          background: rgba(255,255,255,.07); border: 1px solid rgba(255,255,255,.14);
          border-radius: 999px; outline: none; }
  input:focus { border-color: #7c5cff; background: rgba(255,255,255,.1);
                box-shadow: 0 0 0 4px rgba(124,92,255,.25); }
  input::placeholder { color: #9aa0b4; }
  .grid { display: flex; flex-wrap: wrap; gap: 14px; justify-content: center; max-width: 720px; }
  a.tile { width: 104px; padding: 16px 6px 12px; border-radius: 16px; text-decoration: none;
           color: #dfe3ee; text-align: center; font-size: 13px;
           background: rgba(255,255,255,.05); border: 1px solid rgba(255,255,255,.08); }
  a.tile {  border-radius: 20px;
           box-shadow: inset 0 1px 0 rgba(255,255,255,.20), 0 10px 26px rgba(0,0,0,.25);
           transition: background .18s, transform .18s; }
  a.tile:hover { background: rgba(255,255,255,.14); transform: translateY(-3px) scale(1.02); }
  input { 
          box-shadow: inset 0 1px 0 rgba(255,255,255,.25), 0 12px 32px rgba(0,0,0,.30); }
  .avatar { width: 42px; height: 42px; margin: 0 auto 9px; border-radius: 50%;
            display: grid; place-items: center; font-size: 19px; font-weight: 700; color: #fff; }
  footer { color: #7d8398; font-size: 12.5px; }

  /* Upgrade visual 1.13 */
  body { background:
      radial-gradient(1000px 560px at 50% -12%, rgba(124,92,255,.50), transparent 62%),
      radial-gradient(760px 460px at 88% 112%, rgba(0,194,168,.38), transparent 58%),
      radial-gradient(560px 380px at 6% 108%, rgba(59,130,246,.30), transparent 60%),
      linear-gradient(180deg, #191b26, #101116); }
  .mark { background: linear-gradient(135deg, #8b6cff, #7c5cff 45%, #00c2a8);
          box-shadow: inset 0 1px 0 rgba(255,255,255,.5), 0 16px 40px rgba(124,92,255,.5); }
  h1 { font-size: 38px; }
  h1 span { background: linear-gradient(90deg, #a78bfa, #2dd4bf);
            -webkit-background-clip: text; background-clip: text; color: transparent; }
  input { transition: border-color .18s, box-shadow .18s, background .18s; }
  a.tile { transition: background .18s, transform .18s, border-color .18s, box-shadow .18s; }
  a.tile:hover { border-color: rgba(167,139,250,.55);
                 box-shadow: inset 0 1px 0 rgba(255,255,255,.25), 0 16px 34px rgba(0,0,0,.35); }
  a.tile:focus-visible, input:focus-visible { outline: 2px solid #a78bfa; outline-offset: 3px; }
  .avatar { box-shadow: inset 0 1px 0 rgba(255,255,255,.4), 0 8px 18px rgba(0,0,0,.35); }
  form { width: min(640px, 92vw); }
  input { height: 56px; }
  a.tile { width: 96px; border-radius: 20px; }
  .avatar { width: 44px; height: 44px; }
  a.tile:hover { transform: translateY(-2px); }
  @keyframes rise { from { opacity: 0; transform: translateY(14px); } to { opacity: 1; transform: none; } }
  .logo, form, .grid, footer { animation: rise .45s ease both; }
  form { animation-delay: .06s; } .grid { animation-delay: .12s; } footer { animation-delay: .18s; }
</style></head>
<body>
  <div class="logo"><div class="mark">M</div><h1>Muse <span>Browser</span></h1></div>
  <form id="search"><input id="q" autofocus autocomplete="off"
        placeholder="Pesquise no Google ou digite um endereço"></form>
  <nav class="grid" id="tiles"></nav>
  <footer>Feito em Rust · motor Chromium (WebView2)</footer>
<script>
  const sites = [
    ["YouTube", "https://www.youtube.com", "#ff0033"],
    ["WhatsApp", "https://web.whatsapp.com", "#25d366"],
    ["Google", "https://www.google.com", "#4285f4"],
    ["GitHub", "https://github.com", "#6e5494"],
    ["KaBuM!", "https://www.kabum.com.br", "#ff6500"],
    ["Amazon", "https://www.amazon.com.br", "#ff9900"],
  ];
  document.getElementById("tiles").innerHTML = sites.map(([name, url, color]) =>
    `<a class="tile" href="${url}"><div class="avatar" style="background:${color}">${name[0]}</div>${name}</a>`
  ).join("");
  document.getElementById("search").addEventListener("submit", (e) => {
    e.preventDefault();
    const q = document.getElementById("q").value.trim();
    if (!q) return;
    if (window.__museSearch) window.__museSearch(q);
    else location.href = "https://www.google.com/search?q=" + encodeURIComponent(q);
  });
</script>
</body></html>"##;

pub const CHROME_HTML: &str = r##"<!doctype html>
<html lang="pt-BR"><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; img-src data:;">
<title>Muse Browser</title>
<style>
  * { box-sizing: border-box; margin: 0; font-family: "Segoe UI", system-ui, sans-serif;
      user-select: none; }
  body { background: #17181d; color: #eceef4; overflow: hidden; }
  #tabs-row { height: 42px; display: flex; align-items: flex-end; gap: 6px; padding: 6px 8px 0; }
  .mark { width: 26px; height: 26px; flex: none; margin-bottom: 5px; border-radius: 8px;
          display: grid; place-items: center; font-weight: 800; font-size: 15px; color: #fff;
          background: linear-gradient(135deg, #7c5cff, #00c2a8); }
  #tabs { display: flex; gap: 4px; flex: 1; min-width: 0; overflow: hidden; }
  .tab { display: flex; align-items: center; gap: 8px; height: 36px; padding: 0 8px 0 12px;
         min-width: 0; flex: 1 1 190px; max-width: 230px; border-radius: 10px 10px 0 0;
         background: #1e2027; color: #aeb4c6; font-size: 13px; cursor: pointer; }
  .tab:hover { background: #262933; }
  .tab.active { background: #2b2e3a; color: #fff; }
  .tab .avatar { width: 18px; height: 18px; flex: none; border-radius: 50%; display: grid;
                 place-items: center; font-size: 10.5px; font-weight: 700; color: #fff;
                 background: #4b5165; }
  .tab .title { flex: 1; min-width: 0; white-space: nowrap; overflow: hidden;
                text-overflow: ellipsis; }
  .tab .close { flex: none; width: 20px; height: 20px; border: 0; border-radius: 6px;
                background: transparent; color: inherit; cursor: pointer; font-size: 13px; }
  .tab .close:hover { background: rgba(255,255,255,.16); }
  .spinner { width: 14px; height: 14px; flex: none; border-radius: 50%;
             border: 2px solid rgba(255,255,255,.25); border-top-color: #a78bfa;
             animation: spin .7s linear infinite; }
  @keyframes spin { to { transform: rotate(360deg); } }
  .icon-btn { flex: none; width: 34px; height: 34px; border: 0; border-radius: 9px;
              background: transparent; color: #cfd4e2; cursor: pointer; display: grid;
              place-items: center; }
  .icon-btn:hover { background: rgba(255,255,255,.1); color: #fff; }
  .icon-btn svg { width: 18px; height: 18px; }
  #new-tab { margin-bottom: 2px; }
  #toolbar { height: 46px; display: flex; align-items: center; gap: 4px; padding: 0 8px;
             background: #2b2e3a; }
  #addr-wrap { flex: 1; display: flex; align-items: center; gap: 8px; height: 36px;
               padding: 0 6px 0 14px; border-radius: 999px; background: #1b1d24;
               border: 1px solid transparent; }
  #addr-wrap:focus-within { border-color: #7c5cff; box-shadow: 0 0 0 3px rgba(124,92,255,.3); }
  #lock { flex: none; color: #8b92a8; display: grid; place-items: center; }
  #lock svg { width: 15px; height: 15px; }
  #lock.secure { color: #34d399; }
  #address { flex: 1; min-width: 0; border: 0; outline: 0; background: transparent;
             color: #eceef4; font-size: 14px; user-select: text; }
  #address::placeholder { color: #8b92a8; }
  #star { width: 28px; height: 28px; }
  #star.fav { color: #fbbf24; }
  #favbar { height: 34px; display: flex; align-items: center; gap: 2px; padding: 0 8px;
            background: #2b2e3a; border-top: 1px solid rgba(255,255,255,.05);
            overflow-x: auto; scrollbar-width: none; }
  #favbar::-webkit-scrollbar { display: none; }
  #favbar[hidden] { display: none; }
  .fav-chip { display: flex; align-items: center; gap: 7px; flex: none; max-width: 190px;
              padding: 4px 10px 4px 5px; border: 0; border-radius: 8px; cursor: pointer;
              background: transparent; color: #dfe3ef; font-size: 12.5px; }
  .fav-chip:hover { background: rgba(255,255,255,.09); }
  .fav-chip .avatar { width: 18px; height: 18px; font-size: 10px; border-radius: 5px; }
  .fav-chip span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .fav-empty { color: #8b92a8; font-size: 12.5px; padding: 0 6px; }
  #panel { background: #22242e; border-top: 1px solid rgba(255,255,255,.07);
           overflow-y: auto; padding: 10px 12px; }
  #panel[hidden] { display: none; }
  .menu-item { display: flex; align-items: center; gap: 12px; width: 100%; padding: 10px 12px;
               border: 0; border-radius: 10px; background: transparent; color: #e5e8f2;
               font-size: 14px; text-align: left; cursor: pointer; }
  .menu-item:hover { background: rgba(255,255,255,.08); }
  .menu-item .hint { margin-left: auto; color: #8b92a8; font-size: 12px; }
  .panel-head { display: flex; align-items: center; padding: 2px 6px 10px; }
  .panel-head h2 { font-size: 15px; flex: 1; }
  .panel-head button { border: 0; border-radius: 8px; padding: 6px 10px; cursor: pointer;
                       background: rgba(255,255,255,.08); color: #e5e8f2; font-size: 12.5px; }
  .entry { display: flex; align-items: center; gap: 10px; width: 100%; padding: 8px 10px;
           border: 0; border-radius: 10px; background: transparent; color: #e5e8f2;
           text-align: left; cursor: pointer; font-size: 13.5px; }
  .entry:hover { background: rgba(255,255,255,.08); }
  .ext-install { display: flex; gap: 8px; padding: 0 6px 10px; }
  .ext-install input { flex: 1; min-width: 0; padding: 6px 10px; border: 1px solid rgba(255,255,255,.16);
    border-radius: 8px; font: inherit; font-size: 13px; outline: none;
    background: rgba(255,255,255,.06); color: #e5e8f2; }
  .ext-install input:focus { border-color: #6d5cff; }
  .ext-install button { border: 0; border-radius: 8px; padding: 6px 10px; cursor: pointer;
    background: rgba(255,255,255,.08); color: #e5e8f2; font-size: 12.5px; white-space: nowrap; }
  .entry .t { flex: 1; min-width: 0; white-space: nowrap; overflow: hidden;
              text-overflow: ellipsis; }
  .entry .u { color: #8b92a8; font-size: 12px; max-width: 45%; white-space: nowrap;
              overflow: hidden; text-overflow: ellipsis; }
  .entry .del { flex: none; border: 0; background: transparent; color: #8b92a8;
                cursor: pointer; font-size: 14px; padding: 2px 6px; border-radius: 6px; }
  .entry .del:hover { color: #fff; background: rgba(255,255,255,.14); }
  .empty { color: #8b92a8; font-size: 13.5px; padding: 14px 8px; }
  #find-row { display: flex; gap: 8px; align-items: center; }
  #find-input { flex: 1; height: 36px; padding: 0 14px; border-radius: 999px; outline: 0;
                border: 1px solid rgba(255,255,255,.14); background: #1b1d24; color: #eceef4;
                font-size: 14px; user-select: text; }
  .about { padding: 8px; color: #c9cede; font-size: 14px; line-height: 1.65; }
  #toast { position: fixed; top: 96px; right: 12px; z-index: 50; max-width: 440px;
           padding: 11px 16px; border-radius: 12px; background: #101116; color: #eceef4;
           border: 1px solid rgba(167,139,250,.55); font-size: 13.5px; line-height: 1.45;
           box-shadow: 0 14px 36px rgba(0,0,0,.5); opacity: 0; pointer-events: none;
           transition: opacity .25s; }
  #toast.show { opacity: 1; }
  /* Liquid Glass */
  body { background:
      radial-gradient(620px 240px at 12% -60px, rgba(124,92,255,.55), transparent 65%),
      radial-gradient(560px 220px at 88% -70px, rgba(0,194,168,.45), transparent 65%),
      radial-gradient(480px 200px at 55% 130%, rgba(59,130,246,.35), transparent 65%),
      linear-gradient(180deg, #232633, #171922); }
  #tabs-row, #toolbar, #favbar { background: transparent; border: 0; }
  .tab { border-radius: 14px; margin-bottom: 4px; height: 34px;
         background: rgba(255,255,255,.06); color: #c3c9da;
         border: 1px solid rgba(255,255,255,.10);
         
         box-shadow: inset 0 1px 0 rgba(255,255,255,.14), 0 4px 14px rgba(0,0,0,.18);
         transition: background .18s, transform .18s; }
  .tab:hover { background: rgba(255,255,255,.12); }
  .tab.active { background: rgba(255,255,255,.18); color: #fff;
         border-color: rgba(255,255,255,.28);
         box-shadow: inset 0 1px 0 rgba(255,255,255,.35), 0 6px 20px rgba(0,0,0,.25); }
  .mark { border-radius: 10px; box-shadow: inset 0 1px 0 rgba(255,255,255,.45),
          0 6px 16px rgba(124,92,255,.45); }
  .icon-btn { border-radius: 12px; transition: background .15s, transform .15s; }
  .icon-btn:hover { background: rgba(255,255,255,.14);
         box-shadow: inset 0 1px 0 rgba(255,255,255,.25); }
  .icon-btn:active { transform: scale(.92); }
  #addr-wrap { background: rgba(255,255,255,.09);
         border: 1px solid rgba(255,255,255,.16);
         
         box-shadow: inset 0 1px 0 rgba(255,255,255,.22), 0 6px 18px rgba(0,0,0,.20); }
  #addr-wrap:focus-within { border-color: rgba(167,139,250,.75);
         box-shadow: inset 0 1px 0 rgba(255,255,255,.3), 0 0 0 3px rgba(124,92,255,.35); }
  .fav-chip { border-radius: 999px; background: rgba(255,255,255,.07);
         border: 1px solid rgba(255,255,255,.10);
         
         box-shadow: inset 0 1px 0 rgba(255,255,255,.16); }
  .fav-chip:hover { background: rgba(255,255,255,.16); }
  #panel { margin: 4px 8px 8px; border-radius: 18px;
         background: rgba(34,36,48,.90);
         border: 1px solid rgba(255,255,255,.16);
         
         box-shadow: inset 0 1px 0 rgba(255,255,255,.22), 0 18px 44px rgba(0,0,0,.40); }
  .menu-item, .entry { border-radius: 12px; }
  .menu-item:hover, .entry:hover { background: rgba(255,255,255,.12);
         box-shadow: inset 0 1px 0 rgba(255,255,255,.18); }
  #find-input, .ext-install input { background: rgba(255,255,255,.09);
         border: 1px solid rgba(255,255,255,.16);  }
  #toast { background: rgba(40,42,58,.92); border: 1px solid rgba(255,255,255,.22);
          border-radius: 16px;
         box-shadow: inset 0 1px 0 rgba(255,255,255,.28), 0 16px 40px rgba(0,0,0,.45); }
  #downloads { margin: 2px 8px 6px; padding: 8px 12px; border-radius: 16px;
         background: rgba(34,36,48,.90); border: 1px solid rgba(255,255,255,.16);
         
         box-shadow: inset 0 1px 0 rgba(255,255,255,.22), 0 14px 36px rgba(0,0,0,.38); }
  #downloads[hidden] { display: none; }
  .dl-row { display: flex; align-items: center; gap: 10px; padding: 4px 0; font-size: 12.5px; }
  .dl-name { flex: 0 1 220px; min-width: 0; overflow: hidden; text-overflow: ellipsis;
             white-space: nowrap; color: #eef1f8; }
  .dl-bar { flex: 1; height: 8px; border-radius: 999px; overflow: hidden;
            background: rgba(255,255,255,.14); box-shadow: inset 0 1px 2px rgba(0,0,0,.35); }
  .dl-fill { height: 100%; border-radius: 999px; transition: width .25s;
             background: linear-gradient(90deg, #7c5cff, #00c2a8);
             box-shadow: inset 0 1px 0 rgba(255,255,255,.45); }
  .dl-fill.done { background: linear-gradient(90deg, #22c55e, #00c2a8); }
  .dl-info { flex: none; color: #aeb6ca; min-width: 118px; text-align: right; }
  .dl-clear { flex: none; border: 0; background: transparent; color: #8b92a8;
              cursor: pointer; font-size: 14px; padding: 2px 6px; border-radius: 6px; }
  .dl-clear:hover { color: #fff; background: rgba(255,255,255,.14); }
  .tab.pinned { flex: 0 0 52px; max-width: 52px; justify-content: center; padding: 0 4px; }
  .tab.pinned .title, .tab.pinned .close { display: none; }
  .set-row { display: flex; align-items: center; gap: 10px; padding: 9px 12px; font-size: 14px; color: #e5e8f2; }
  .set-row span { flex: 1; }
  .set-row select { background: rgba(255,255,255,.10); color: #fff; border: 1px solid rgba(255,255,255,.2);
                    border-radius: 8px; padding: 5px 8px; font: inherit; font-size: 13px; }
  .set-row select option { color: #111; }
  #incognito-badge { display: none; flex: none; margin-bottom: 6px; padding: 3px 10px; border-radius: 999px;
                     background: rgba(255,255,255,.16); border: 1px solid rgba(255,255,255,.3);
                     font-size: 11.5px; font-weight: 700; color: #fff; }
  body.compact { display: flex; flex-wrap: wrap; align-items: stretch; }
  body.compact #tabs-row { flex: 1 1 42%; min-width: 0; height: 46px; padding-top: 6px; }
  body.compact #toolbar { flex: 1 1 58%; min-width: 0; height: 46px; }
  body.compact #favbar, body.compact #downloads, body.compact #panel, body.compact #toast { flex: 1 1 100%; }
  body.compact .mark { display: none; }
  body.compact #toast { top: 54px; }
  @media (max-width: 820px) {
    body.compact #tabs-row, body.compact #toolbar { flex: 1 1 100%; }
  }
  .about b { color: #fff; }

  /* Upgrade visual 1.13 */
  ::selection { background: rgba(124,92,255,.55); }
  .tab { position: relative; transition: background .16s, color .16s, transform .16s, border-color .16s; }
  .tab.active { background: linear-gradient(180deg, rgba(255,255,255,.22), rgba(255,255,255,.13));
                border-color: rgba(167,139,250,.55); }
  .tab.active::after { content: ""; position: absolute; left: 14px; right: 14px; bottom: 3px;
                height: 2px; border-radius: 2px;
                background: linear-gradient(90deg, #7c5cff, #00c2a8); }
  .tab:active { transform: scale(.985); }
  .tab .close { opacity: 0; transition: opacity .14s, background .14s; }
  .tab:hover .close, .tab.active .close, .tab:focus-within .close { opacity: 1; }
  .icon-btn:focus-visible, .menu-item:focus-visible, .entry:focus-visible,
  .fav-chip:focus-visible, .tab:focus-visible, .tab .close:focus-visible { outline: 2px solid rgba(167,139,250,.85); outline-offset: 1px; }
  #addr-wrap { transition: border-color .16s, box-shadow .16s, background .16s; }
  #addr-wrap:hover { background: rgba(255,255,255,.12); }
  #star.fav svg { fill: #fbbf24; }
  .fav-chip { transition: background .15s, transform .15s; }
  .fav-chip:hover { transform: translateY(-1px); }
  .menu-item, .entry { transition: background .13s; }
  .menu-item:active, .entry:active { background: rgba(124,92,255,.28); }
  .panel-head h2 { letter-spacing: .2px; }
  .panel-head button, .ext-install button { transition: background .14s, transform .14s; }
  .panel-head button:hover, .ext-install button:hover { background: rgba(255,255,255,.16); }
  .panel-head button:active, .ext-install button:active { transform: scale(.96); }
  @keyframes panel-in { from { opacity: 0; transform: translateY(-6px); } to { opacity: 1; transform: none; } }
  #panel:not([hidden]) { animation: panel-in .18s ease both; }
  #toast { transform: translateY(-8px); transition: opacity .22s, transform .22s; }
  #toast.show { transform: none; }
  .dl-fill { position: relative; overflow: hidden; }
  .dl-fill:not(.done)::after { content: ""; position: absolute; inset: 0;
      background: linear-gradient(100deg, transparent 30%, rgba(255,255,255,.35) 50%, transparent 70%);
      animation: shimmer 1.4s linear infinite; }
  @keyframes shimmer { from { transform: translateX(-100%); } to { transform: translateX(100%); } }
  #panel::-webkit-scrollbar { width: 10px; }
  #panel::-webkit-scrollbar-thumb { background: rgba(255,255,255,.18); border-radius: 6px;
      border: 2px solid transparent; background-clip: padding-box; }
  #panel::-webkit-scrollbar-thumb:hover { background: rgba(255,255,255,.3); background-clip: padding-box; }
  #tabs { overflow-x: auto; scrollbar-width: none; }
  #tabs::-webkit-scrollbar { display: none; }
  .tab { min-width: 72px; }
  .tab.active { min-width: 128px; }
  @media (max-width: 820px) {
    body.compact #tabs-row { flex: 1 1 38%; }
    body.compact #toolbar { flex: 1 1 62%; }
  }
  #loading-bar { position: fixed; left: 0; right: 0; top: 88px; height: 2px; z-index: 40;
      background: linear-gradient(90deg, #7c5cff, #00c2a8); transform-origin: left;
      transform: scaleX(0); opacity: 0; transition: transform .3s ease, opacity .2s; pointer-events: none; }
  #loading-bar.on { transform: scaleX(.72); opacity: 1; }
  body.compact #loading-bar { top: 46px; }

  /* Tokens 1.13 */
  :root { --bg:#14161d; --surface:rgba(255,255,255,.07); --surface-2:rgba(255,255,255,.12);
    --stroke:rgba(255,255,255,.12); --text:#eceef4; --muted:#9aa3ba; --accent:#7c5cff;
    --accent-2:#00c2a8; --danger:#ff7b72; --radius:12px; }
  * { font-family: "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif; }
  .dl-info, .menu-item .hint { font-variant-numeric: tabular-nums; }
  .tab.active { background: var(--surface-2); box-shadow: inset 0 2px 0 var(--accent), 0 6px 20px rgba(0,0,0,.25); }
  .tab.active::after { display: none; }
  .tab .close { width: 24px; height: 24px; }
  .tab.pinned { flex-basis: 40px; max-width: 40px; min-width: 40px; }
  #toolbar { height: 48px; }
  body.compact #toolbar, body.compact #tabs-row { height: 48px; }
  #addr-wrap { height: 38px; background: rgba(0,0,0,.28); }
  .icon-btn { width: 36px; height: 36px; border-radius: 10px; }
  .icon-btn:disabled { opacity: .38; pointer-events: none; }
  .fav-chip { height: 28px; max-width: 180px; }
  #toast { max-width: min(380px, calc(100vw - 24px)); }
  .dl-bar { } [role="progressbar"] { }
  @media (prefers-reduced-motion: reduce) {
    * { animation: none !important; transition: none !important; }
  }
  .tab .spinner { display: none; }
  .tab.loading .spinner { display: block; }
  .tab.loading .avatar { display: none; }
</style></head>
<body>
  <div id="tabs-row">
    <div class="mark">M</div>
    <span id="incognito-badge">Anônimo</span><div id="tabs"></div>
    <button class="icon-btn" id="new-tab" title="Nova guia (Ctrl+T)">
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"
           stroke-linecap="round"><path d="M12 5v14M5 12h14"/></svg>
    </button>
  </div>
  <div id="toolbar">
    <button class="icon-btn" id="back" title="Voltar (Alt+←)">
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"
           stroke-linecap="round" stroke-linejoin="round"><path d="M15 5l-7 7 7 7"/></svg></button>
    <button class="icon-btn" id="forward" title="Avançar (Alt+→)">
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"
           stroke-linecap="round" stroke-linejoin="round"><path d="M9 5l7 7-7 7"/></svg></button>
    <button class="icon-btn" id="reload" title="Recarregar (F5)">
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"
           stroke-linecap="round" stroke-linejoin="round">
        <path d="M20 12a8 8 0 1 1-2.34-5.66M20 3v5h-5"/></svg></button>
    <button class="icon-btn" id="home" title="Página inicial">
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"
           stroke-linecap="round" stroke-linejoin="round">
        <path d="M3 11l9-8 9 8M5 10v10h14V10"/></svg></button>
    <div id="addr-wrap">
      <span id="lock"></span>
      <input id="address" autocomplete="off" spellcheck="false"
             placeholder="Pesquise ou digite um endereço">
      <button class="icon-btn" id="star" title="Favoritar (Ctrl+D)">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"
             stroke-linejoin="round">
          <path d="M12 3.5l2.6 5.3 5.9.9-4.3 4.1 1 5.8-5.2-2.7-5.2 2.7 1-5.8L3.5 9.7l5.9-.9z"/></svg>
      </button>
    </div>
    <button class="icon-btn" id="menu" title="Menu">
      <svg viewBox="0 0 24 24" fill="currentColor">
        <circle cx="12" cy="5" r="1.9"/><circle cx="12" cy="12" r="1.9"/>
        <circle cx="12" cy="19" r="1.9"/></svg></button>
  </div>
  <div id="favbar"></div>
  <div id="downloads" hidden></div>
  <div id="panel" hidden></div>
  <div id="loading-bar"></div>
  <div id="toast" role="status" aria-live="polite"></div>
<script>
  const send = (cmd, extra) =>
    window.ipc.postMessage(JSON.stringify(Object.assign({ cmd }, extra || {})));
  const $ = (id) => document.getElementById(id);
  const esc = (s) => String(s ?? "").replace(/[&<>"']/g,
    (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
  const colors = ["#7c5cff", "#00c2a8", "#f59e0b", "#ef4444", "#3b82f6", "#ec4899", "#22c55e"];
  const colorFor = (host) => {
    let h = 0; for (const c of host || "?") h = (h * 31 + c.charCodeAt(0)) >>> 0;
    return colors[h % colors.length];
  };
  let state = { tabs: [], address: "", secure: false, isFavorite: false,
                favorites: [], history: [], zoom: 1, extensions: [], downloads: [] };
  let panelKind = null;

  const lockSvg = '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"><rect x="5" y="11" width="14" height="9" rx="2"/><path d="M8 11V8a4 4 0 0 1 8 0v3"/></svg>';
  const globeSvg = '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="12" cy="12" r="9"/><path d="M3 12h18M12 3c2.5 2.6 3.8 5.7 3.8 9S14.5 18.4 12 21c-2.5-2.6-3.8-5.7-3.8-9S9.5 5.6 12 3z"/></svg>';

  let tabsSig = "", favSig = "", dlSig = "";
  function renderTabs() {
    // Structural signature only: active/loading changes toggle
    // classes in place instead of rebuilding every tab + listener.
    const sig = state.tabs.map((t) =>
      [t.id, t.title, t.host, t.pinned, t.muted].join("\u0001")).join("\u0002");
    if (sig === tabsSig) {
      for (const el of document.querySelectorAll(".tab")) {
        const t = state.tabs.find((x) => x.id === Number(el.dataset.id));
        if (!t) continue;
        el.classList.toggle("active", !!t.active);
        el.classList.toggle("loading", !!t.loading);
      }
      return;
    }
    tabsSig = sig;
    $("tabs").innerHTML = state.tabs.map((t) => `
      <div class="tab ${t.active ? "active" : ""} ${t.pinned ? "pinned" : ""} ${t.loading ? "loading" : ""}" data-id="${t.id}" title="${esc(t.title)}">
        <div class="spinner"></div>
        <div class="avatar" style="background:${colorFor(t.host)}">${esc((t.host || "M")[0].toUpperCase())}</div>
        <span class="title">${t.muted ? "🔇 " : ""}${esc(t.title || "Nova guia")}</span>
        <button class="close" data-close="${t.id}" title="Fechar guia">✕</button>
      </div>`).join("");
    for (const el of document.querySelectorAll(".tab")) {
      el.addEventListener("click", (e) => {
        if (e.target.dataset.close) send("close-tab", { id: Number(e.target.dataset.close) });
        else send("activate-tab", { id: Number(el.dataset.id) });
      });
      el.addEventListener("auxclick", (e) => {
        if (e.button === 1) send("close-tab", { id: Number(el.dataset.id) });
      });
      if (!el.title.includes("duplicar")) el.title = (el.title || "") + "\nBotão direito: menu da guia · clique duplo: duplicar";
      el.addEventListener("contextmenu", (e) => {
        e.preventDefault();
        openTabMenu(Number(el.dataset.id));
      });
      el.addEventListener("dblclick", () => send("duplicate-tab", { id: Number(el.dataset.id) }));
    }
  }

  // Signature of only the state slice the open panel actually shows,
  // so unrelated updates (download progress, address change) never
  // rebuild it. Downloads use structure only; progress updates in place.
  function panelSlice(kind) {
    switch (kind) {
      case "menu": return JSON.stringify([kind, state.compact, state.bookmarksBar,
        state.restoreTabs, state.zoom, state.updateReadyVersion]);
      case "settings": return JSON.stringify([kind, state.searchEngine, state.compact,
        state.bookmarksBar, state.restoreTabs, state.updateStatus, state.updateReadyVersion]);
      case "extensions": return JSON.stringify([kind, state.extensions,
        /chromewebstore\.google\.com\/detail\//.test(state.address || "")]);
      case "history": return JSON.stringify([kind, state.history]);
      case "favorites": return JSON.stringify([kind, state.favorites]);
      case "downloads": return JSON.stringify([kind,
        (state.downloads || []).map((d) => [d.name, d.done, d.path])]);
      default: return null; // find/about/tab-menu/ext-confirm: never auto-rebuild
    }
  }
  function updateDownloadsPanel() {
    for (const el of document.querySelectorAll("[data-dl-name]")) {
      const d = (state.downloads || []).find((x) => x.name === el.dataset.dlName);
      const status = el.querySelector(".dl-status");
      if (d && status) status.textContent = d.done ? "concluído ✓"
        : (d.total > 0 ? Math.round(d.received * 100 / d.total) + "%" : "baixando…");
    }
  }

  function setPanel(kind, html, height) {
    panelKind = kind;
    const panel = $("panel");
    $("menu").setAttribute("aria-expanded", kind ? "true" : "false");
    if (!kind) {
      window.__panelSig = "";
      panel.hidden = true; panel.innerHTML = ""; send("panel", { height: 0 }); return;
    }
    panel.hidden = false;
    panel.setAttribute("role", "dialog");
    panel.style.height = height + "px";
    panel.innerHTML = html;
    window.__panelSig = panelSlice(kind);
    send("panel", { height: height + 12 });
  }
  const closePanel = () => setPanel(null);

  function openMenu() {
    if (panelKind === "menu") return closePanel();
    const zoomPct = Math.round((state.zoom || 1) * 100);
    setPanel("menu", `
      <button class="menu-item" data-act="new-tab">Nova guia <span class="hint">Ctrl+T</span></button>
      <button class="menu-item" data-act="open-file">Abrir arquivo (PDF…) <span class="hint">Ctrl+O</span></button>
      <button class="menu-item" data-act="incognito">Nova janela anônima <span class="hint">Ctrl+Shift+N</span></button>
      <button class="menu-item" data-act="new-window">Nova janela <span class="hint">Ctrl+N</span></button>
      <button class="menu-item" data-act="duplicate-tab">Duplicar guia atual <span class="hint">Alt+Shift+D</span></button>
      <button class="menu-item" data-act="favorites">Favoritos <span class="hint">Ctrl+D</span></button>
      <button class="menu-item" data-act="history">Histórico <span class="hint">Ctrl+H</span></button>
      <button class="menu-item" data-act="downloads">Downloads <span class="hint">Ctrl+J</span></button>
      <button class="menu-item" data-act="save-page">Salvar página <span class="hint">Ctrl+S</span></button>
      <button class="menu-item" data-act="pip">Vídeo flutuante (PiP)</button>
      <button class="menu-item" data-act="translate">Traduzir página</button>
      <button class="menu-item" data-act="settings">Configurações</button>
      <button class="menu-item" data-act="toggle-compact">${state.compact ? "✓ " : ""}Modo compacto (mais espaço)</button>
      <button class="menu-item" data-act="toggle-bookmarks-bar">${state.bookmarksBar ? "Ocultar" : "Mostrar"} barra de favoritos <span class="hint">Ctrl+Shift+B</span></button>
      <button class="menu-item" data-act="passwords">Senhas salvas</button>
      <button class="menu-item" data-act="toggle-restore-tabs">${state.restoreTabs ? "✓ " : ""}Restaurar guias ao abrir</button>
      <button class="menu-item" data-act="extensions">Extensões</button>
      <button class="menu-item" data-act="open-downloads-folder">Pasta de downloads</button>
      <button class="menu-item" data-act="find">Localizar na página <span class="hint">Ctrl+F</span></button>
      <div class="menu-item" style="cursor:default">Zoom
        <span class="hint">
          <button class="del" data-act="zoom-out" style="font-size:17px">−</button>
          ${zoomPct}%
          <button class="del" data-act="zoom-in" style="font-size:17px">+</button>
          <button class="del" data-act="zoom-reset">Redefinir</button>
        </span></div>
      <button class="menu-item" data-act="fullscreen">Tela cheia <span class="hint">F11</span></button>
      <button class="menu-item" data-act="devtools">Ferramentas de desenvolvedor <span class="hint">F12</span></button>
      ${state.updateReadyVersion ? `<button class="menu-item" data-act="restart-update">⬆ Reiniciar para atualizar (${esc(state.updateReadyVersion)})</button>` : ""}
      <button class="menu-item" data-act="check-updates">Verificar atualizações</button>
      <button class="menu-item" data-act="about">Sobre o Muse Browser</button>`, Math.min(640, Math.max(320, window.innerHeight + 420)));
    wirePanel();
  }

  function openTabMenu(id) {
    const tab = state.tabs.find((t) => t.id === id) || {};
    setPanel("tab-menu", `
      <button class="menu-item" data-tab-act="duplicate-tab">Duplicar guia</button>
      <button class="menu-item" data-tab-act="pin-tab">${tab.pinned ? "Desafixar guia" : "Fixar guia"}</button>
      <button class="menu-item" data-tab-act="mute-tab">${tab.muted ? "Ativar som da guia" : "Silenciar guia"}</button>
      <button class="menu-item" data-tab-act="close-other-tabs">Fechar as outras guias</button>
      <button class="menu-item" data-tab-act="close-right-tabs">Fechar guias à direita</button>
      <button class="menu-item" data-tab-act="close-tab">Fechar guia</button>`, 252);
    for (const el of document.querySelectorAll("[data-tab-act]")) {
      el.addEventListener("click", () => { send(el.dataset.tabAct, { id }); closePanel(); });
    }
  }
  function openDownloads() {
    const list = state.downloads || [];
    const body = list.length ? list.map((d) => `
      <div class="entry" data-download="${esc(d.path || "")}" data-dl-name="${esc(d.name)}" title="Clique para mostrar na pasta">
        <span class="t">${esc(d.name)}</span>
        <span class="u dl-status">${d.done ? "concluído ✓" : (d.total > 0 ? Math.round(d.received * 100 / d.total) + "%" : "baixando…")}</span></div>`).join("")
      : '<div class="empty">Nenhum download ainda. Os arquivos ficam na pasta Downloads do Windows e a lista fica salva aqui.</div>';
    setPanel("downloads", `<div class="panel-head"><h2>Downloads</h2>
      ${list.length ? '<button data-act="clear-downloads">Limpar lista</button>' : ""}
      <button data-act="open-downloads-folder">Abrir pasta</button></div>` + body, 320);
    wirePanel();
    for (const el of document.querySelectorAll("[data-download]")) {
      el.addEventListener("click", () => {
        if (el.dataset.download) send("show-download", { value: el.dataset.download });
      });
    }
  }
  function openSettings() {
    const engine = state.searchEngine || "google";
    const opt = (v, label) => `<option value="${v}" ${engine === v ? "selected" : ""}>${label}</option>`;
    setPanel("settings", `
      <div class="panel-head"><h2>Configurações</h2></div>
      <div class="set-row"><span>Motor de busca</span>
        <select id="set-engine">${opt("google","Google")}${opt("bing","Bing")}${opt("duckduckgo","DuckDuckGo")}${opt("brave","Brave")}</select></div>
      <button class="menu-item" data-act="toggle-compact">${state.compact ? "✓ " : ""}Modo compacto (mais espaço)</button>
      <button class="menu-item" data-act="toggle-bookmarks-bar">${state.bookmarksBar ? "✓ " : ""}Barra de favoritos</button>
      <button class="menu-item" data-act="toggle-restore-tabs">${state.restoreTabs ? "✓ " : ""}Restaurar guias ao abrir</button>
      <button class="menu-item" data-act="passwords">Senhas salvas</button>
      <button class="menu-item" data-act="gpu">Aceleração por hardware: habilitada (verificar GPU)</button>
      <button class="menu-item" data-act="clear-browsing-data">Limpar dados de navegação (histórico e cookies)</button>
      <button class="menu-item" data-act="open-downloads-folder">Pasta de downloads</button>
      <div class="about">Versão ${esc(state.version || "{VERSION}")}${state.updateStatus ? `<br>${esc(state.updateStatus)}` : ""}</div>
      ${state.updateReadyVersion ? `<button class="menu-item" data-act="restart-update">⬆ Reiniciar para atualizar (${esc(state.updateReadyVersion)})</button>` : ""}
      <button class="menu-item" data-act="check-updates">Verificar atualizações</button>`, 560);
    wirePanel();
    $("set-engine").addEventListener("change", (e) => send("set-search-engine", { value: e.target.value }));
  }
  function openList(kind) {
    const items = kind === "history" ? state.history : state.favorites;
    const title = kind === "history" ? "Histórico" : "Favoritos";
    const head = `<div class="panel-head"><h2>${title}</h2>
      ${kind === "history" && items.length
        ? '<button data-act="clear-history">Limpar histórico</button>' : ""}</div>`;
    const body = items.length ? items.map((e) => `
      <div class="entry" data-url="${esc(e.url)}">
        <span class="t">${esc(e.title || e.url)}</span><span class="u">${esc(e.url)}</span>
        ${kind === "favorites"
          ? `<button class="del" data-remove="${esc(e.url)}" title="Remover">✕</button>` : ""}
      </div>`).join("")
      : `<div class="empty">${kind === "history"
          ? "Nada por aqui ainda. Navegue um pouco e volte."
          : "Nenhum favorito ainda. Toque na estrela na barra de endereço."}</div>`;
    setPanel(kind, head + body, 380);
    wirePanel();
  }

  function openFind() {
    setPanel("find", `<div id="find-row">
      <input id="find-input" placeholder="Localizar na página">
      <button class="icon-btn" id="find-prev" title="Anterior">↑</button>
      <button class="icon-btn" id="find-next" title="Próximo">↓</button>
      <button class="icon-btn" id="find-close" title="Fechar">✕</button></div>`, 58);
    const input = $("find-input");
    input.focus();
    const go = (back) => send("find", { text: input.value, back: !!back });
    input.addEventListener("keydown", (e) => {
      if (e.key === "Enter") go(e.shiftKey);
      if (e.key === "Escape") { closePanel(); send("focus-page"); }
    });
    $("find-next").onclick = () => go(false);
    $("find-prev").onclick = () => go(true);
    $("find-close").onclick = () => { closePanel(); send("focus-page"); };
  }

  function openAbout() {
    setPanel("about", `<div class="about">
      <b>Muse Browser {VERSION}</b><br>
      Navegador feito em <b>Rust</b>, com o motor <b>Chromium</b> do WebView2
      (o mesmo do Microsoft Edge, já presente no Windows 11).<br>
      Extensões da Chrome Web Store funcionam: menu ⋮ → Extensões.<br>
      Atalhos: Ctrl+T nova guia · Ctrl+W fechar · Ctrl+L endereço ·
      Ctrl+F localizar · Ctrl+D favoritar · Ctrl+Shift+N anônimo · Ctrl+J downloads · F11 tela cheia · F12 DevTools.
      ${state.updateStatus ? `<br>${esc(state.updateStatus)}` : ""}
      </div>
      ${state.updateReadyVersion ? `<button class="menu-item" data-act="restart-update">⬆ Reiniciar para atualizar (${esc(state.updateReadyVersion)})</button>` : ""}
      <button class="menu-item" data-act="check-updates">Verificar atualizações</button>`, 260);
    wirePanel();
  }

  function openExtensions() {
    const items = state.extensions || [];
    const onStorePage = /chromewebstore\.google\.com\/detail\//.test(state.address || "");
    const head = `<div class="panel-head"><h2>Extensões</h2>
      ${onStorePage ? '<button id="install-current-extension">Instalar a extensão desta página</button>' : ""}
      <button data-act="open-store">Chrome Web Store</button>
      <button data-act="install-extension-file">Instalar arquivo .crx/.zip</button>
      <button data-act="open-extensions-folder">Abrir pasta</button></div>
      <div class="ext-install">
        <input id="ext-link" placeholder="Cole o link da extensão na Chrome Web Store">
        <button id="ext-link-btn">Instalar pelo link</button>
      </div>`;
    const body = items.length ? items.map((e) => `
      <div class="entry" ${e.page ? `data-ext="${esc(e.id)}" data-page="${esc(e.page)}"` : ""}>
        <span class="t"><b>${esc(e.name)}</b>${e.version ? ` <span class="u">v${esc(e.version)}</span>` : ""}
          ${e.description ? `<br><span class="u">${esc(e.description)}</span>` : ""}</span>
        ${e.page ? '<span class="u">abrir ›</span>' : ""}
        <button class="del" data-uninstall="${esc(e.id)}" title="Desinstalar extensão">✕</button>
      </div>`).join("")
      : `<div class="empty">Nenhuma extensão instalada ainda. Abra a Chrome Web Store,
         escolha uma extensão e toque em instalar — ou instale um arquivo .crx/.zip.</div>`;
    setPanel("extensions", head + body, 420);
    wirePanel();
    const installBtn = document.getElementById("install-current-extension");
    if (installBtn) installBtn.addEventListener("click", () => {
      send("install-from-store", { value: state.address });
      closePanel();
    });
    const linkBtn = document.getElementById("ext-link-btn");
    if (linkBtn) linkBtn.addEventListener("click", () => {
      const value = document.getElementById("ext-link").value.trim();
      if (value) { send("install-from-store", { value }); closePanel(); }
    });
    for (const el of document.querySelectorAll("[data-uninstall]")) {
      el.addEventListener("click", (e) => {
        e.stopPropagation();
        if (confirm("Desinstalar esta extensão?")) send("uninstall-extension", { id: el.dataset.uninstall });
        closePanel();
      });
    }
    for (const el of document.querySelectorAll("[data-ext]")) {
      el.addEventListener("click", () => {
        send("open-extension", { id: el.dataset.ext, page: el.dataset.page });
        closePanel();
      });
    }
  }

  let toastTimer = null;
  window.__toast = (message) => {
    const toast = $("toast");
    toast.textContent = message;
    toast.classList.add("show");
    // Ask Rust to expand the chrome area by the toast's height:
    // otherwise the page webview below clips it and the notice
    // (download started/finished, extension installed) never shows.
    requestAnimationFrame(() =>
      send("toast-height", { height: toast.offsetHeight + 16 }));
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => {
      toast.classList.remove("show");
      send("toast-height", { height: 0 });
    }, 5200);
  };
  window.__openExtensions = openExtensions;
  window.__openExtensionConfirm = () => {
    const pending = state.pendingExtension;
    if (!pending) return;
    const dangerous = ["<all_urls>", "cookies", "webRequest", "webRequestBlocking", "scripting", "clipboardRead", "history", "tabs", "debugger", "proxy", "privacy"];
    const perms = (pending.permissions || []).length
      ? pending.permissions.map((perm) => dangerous.includes(perm) || perm.includes("://")
          ? `<div class="entry"><span class="t" style="color:#ff7b72">⚠ ${esc(perm)} (sensível)</span></div>`
          : `<div class="entry"><span class="t">${esc(perm)}</span></div>`).join("")
      : '<div class="empty">Sem permissões especiais declaradas.</div>';
    const origin = pending.origin === "store"
      ? "Origem: Chrome Web Store."
      : "⚠ Origem: arquivo local não verificado — só instale se confiar em quem te passou.";
    setPanel("ext-confirm", `<div class="panel-head"><h2>Instalar extensão?</h2></div>
      <div class="about"><b>${esc(pending.name)}</b>${pending.version ? ` v${esc(pending.version)}` : ""}<br>
      ${origin}<br>Ela pede estas permissões:</div>` + perms + `
      <button class="menu-item" data-act="confirm-extension-install">Instalar extensão</button>
      <button class="menu-item" data-act="cancel-extension-install">Cancelar</button>`, 420);
    wirePanel();
  };
  window.__openDownloads = openDownloads;
  window.__openHistory = () => openList("history");

  function wirePanel() {
    for (const el of document.querySelectorAll("[data-act]")) {
      el.addEventListener("click", (e) => {
        e.stopPropagation();
        const act = el.dataset.act;
        if (act === "extensions") openExtensions();
        else if (act === "favorites") openList("favorites");
        else if (act === "history") openList("history");
        else if (act === "find") openFind();
        else if (act === "about") openAbout();
        else if (act === "settings") openSettings();
        else if (act === "downloads") openDownloads();
        else { send(act); if (!act.startsWith("zoom")) closePanel(); }
      });
    }
    for (const el of document.querySelectorAll(".entry[data-url]")) {
      el.addEventListener("click", (e) => {
        if (e.target.dataset.remove) {
          send("remove-favorite", { url: e.target.dataset.remove });
          return;
        }
        send("navigate", { value: el.dataset.url });
        closePanel();
      });
    }
  }

  function renderFavbar() {
    const sig = JSON.stringify([state.bookmarksBar, state.favorites]);
    if (sig === favSig) return;
    favSig = sig;
    const bar = $("favbar");
    bar.hidden = !state.bookmarksBar;
    if (!state.bookmarksBar) return;
    if (!state.favorites.length) {
      bar.innerHTML = '<span class="fav-empty">Barra de favoritos — aperte Ctrl+D numa página para fixar aqui</span>';
      return;
    }
    bar.innerHTML = state.favorites.map((f) => {
      let host = ""; try { host = new URL(f.url).hostname.replace(/^www\./, ""); } catch (e) {}
      const icon = `<span class="avatar" style="background:${colorFor(host)}">${esc((host || "M")[0].toUpperCase())}</span>`;
      return `<button class="fav-chip" data-fav="${esc(f.url)}" title="${esc(f.title)}\n${esc(f.url)}\n(botão direito remove)">
        ${icon}
        <span>${esc(f.title || host || f.url)}</span></button>`;
    }).join("");
    for (const el of bar.querySelectorAll("[data-fav]")) {
      el.addEventListener("click", () => send("navigate", { value: el.dataset.fav }));
      el.addEventListener("auxclick", (e) => {
        if (e.button === 1) send("new-tab", { value: el.dataset.fav });
      });
      el.addEventListener("contextmenu", (e) => {
        e.preventDefault();
        if (confirm("Remover este favorito da barra?"))
          send("remove-favorite", { url: el.dataset.fav });
      });
    }
  }
  const fmtBytes = (n) => {
    if (!n) return "0 B";
    const units = ["B", "KB", "MB", "GB"];
    let i = 0; while (n >= 1024 && i < 3) { n /= 1024; i++; }
    return n.toFixed(i ? 1 : 0).replace(".", ",") + " " + units[i];
  };
  let dlRowsSig = "";
  function renderDownloads() {
    const list = state.downloads || [];
    const rowsSig = JSON.stringify(list.map((d) => d.name));
    const box = $("downloads");
    if (rowsSig === dlRowsSig) {
      if (!list.length) return; // no IPC on every update
      // Same rows: update bar width/info in place, no DOM rebuild
      // (and no listener churn) on every progress tick.
      const rows = box.querySelectorAll(".dl-row");
      list.forEach((d, i) => {
        const row = rows[i]; if (!row) return;
        const pct = d.total > 0 ? Math.min(100, Math.round(d.received * 100 / d.total)) : (d.done ? 100 : 0);
        const fill = row.querySelector(".dl-fill");
        if (fill) { fill.style.width = pct + "%"; fill.classList.toggle("done", !!d.done); }
        const info = row.querySelector(".dl-info");
        if (info) info.textContent = d.done ? "concluído ✓"
          : d.total > 0 ? pct + "% · " + fmtBytes(d.received) + " de " + fmtBytes(d.total)
          : fmtBytes(d.received) + " baixados…";
      });
      return;
    }
    dlRowsSig = rowsSig;
    dlSig = JSON.stringify(list);
    box.hidden = !list.length;
    if (!list.length) { send("downloads-height", { height: 0 }); return; }
    box.innerHTML = list.map((d) => {
      const pct = d.total > 0 ? Math.min(100, Math.round(d.received * 100 / d.total)) : (d.done ? 100 : 0);
      const info = d.done ? "concluído ✓"
        : d.total > 0 ? pct + "% · " + fmtBytes(d.received) + " de " + fmtBytes(d.total)
        : fmtBytes(d.received) + " baixados…";
      return `<div class="dl-row"><span class="dl-name" title="${esc(d.name)}">${esc(d.name)}</span>
        <span class="dl-bar"><span class="dl-fill ${d.done ? "done" : ""}" style="display:block;width:${pct}%"></span></span>
        <span class="dl-info">${info}</span>
        <button class="dl-clear" data-clear-dl="${esc(d.name)}" title="Limpar">✕</button></div>`;
    }).join("");
    for (const el of box.querySelectorAll("[data-clear-dl]")) {
      el.addEventListener("click", () => send("clear-download", { name: el.dataset.clearDl }));
    }
    requestAnimationFrame(() => send("downloads-height", { height: box.offsetHeight + 8 }));
  }
  window.__update = (next) => {
    // Partial updates: heavy slices only arrive when they change.
    state = Object.assign({}, state, next);
    renderTabs();
    const activeId = (state.tabs.find((t) => t.active) || {}).id;
    if (activeId !== window.__lastActiveTabId) {
      window.__lastActiveTabId = activeId;
      const activeEl = document.querySelector(".tab.active");
      if (activeEl) activeEl.scrollIntoView({ block: "nearest", inline: "nearest" });
    }
    renderFavbar();
    $("incognito-badge").style.display = state.incognito ? "block" : "none";
    document.body.classList.toggle("compact", !!state.compact);
    renderDownloads();
    const input = $("address");
    if (document.activeElement !== input) input.value = state.address || "";
    if (state.secure !== window.__lastSecure) {
      window.__lastSecure = state.secure;
      $("lock").innerHTML = state.secure ? lockSvg : globeSvg;
    }
    $("lock").className = state.secure ? "secure" : "";
    $("star").classList.toggle("fav", !!state.isFavorite);
    // Never rebuild an open panel while the user is typing in it
    // (extension link, find box): that wiped the input mid-typing.
    const activeTab = state.tabs.find((t) => t.active);
    $("loading-bar").classList.toggle("on", !!(activeTab && activeTab.loading));
    $("reload").title = activeTab && activeTab.loading ? "Parar carregamento" : "Recarregar (F5)";
    $("star").setAttribute("aria-pressed", state.isFavorite ? "true" : "false");
    $("menu").setAttribute("aria-expanded", panelKind ? "true" : "false");
    const typingInPanel = $("panel").contains(document.activeElement)
      && /INPUT|SELECT|TEXTAREA/.test(document.activeElement.tagName);
    if (panelKind === "downloads") updateDownloadsPanel();
    const slice = panelKind ? panelSlice(panelKind) : null;
    if (!typingInPanel && slice && slice !== window.__panelSig) {
      const panel = $("panel");
      const scroll = panel.scrollTop;
      const focused = panel.contains(document.activeElement) ? document.activeElement : null;
      const focusAct = focused && focused.dataset ? focused.dataset.act : null;
      const focusIndex = focused
        ? [...panel.querySelectorAll("[data-act]")].indexOf(focused) : -1;
      if (panelKind === "extensions") openExtensions();
      else if (panelKind === "history" || panelKind === "favorites") openList(panelKind);
      else if (panelKind === "downloads") openDownloads();
      else if (panelKind === "settings") openSettings();
      else if (panelKind === "menu") { panelKind = null; openMenu(); }
      panel.scrollTop = scroll;
      if (focusAct) {
        const acts = [...panel.querySelectorAll("[data-act]")];
        const target = acts[focusIndex] && acts[focusIndex].dataset.act === focusAct
          ? acts[focusIndex]
          : acts.find((el) => el.dataset.act === focusAct);
        if (target) target.focus();
      }
    }
  };
  window.__focusAddress = () => { const i = $("address"); i.focus(); i.select(); };
  window.__openFind = openFind;

  $("new-tab").onclick = () => send("new-tab");
  $("back").onclick = () => send("back");
  $("forward").onclick = () => send("forward");
  $("reload").onclick = () => {
    const t = state.tabs.find((x) => x.active);
    send(t && t.loading ? "stop" : "reload");
  };
  $("home").onclick = () => send("home");
  $("star").onclick = () => send("favorite");
  $("menu").onclick = openMenu;
  document.querySelectorAll("button[title]").forEach((b) => b.setAttribute("aria-label", b.title));
  addEventListener("keydown", (e) => {
    if (e.key === "Escape" && panelKind) closePanel();
  });

  const address = $("address");
  address.addEventListener("focus", () => address.select());
  address.addEventListener("keydown", (e) => {
    if (e.key === "Enter") { send("navigate", { value: address.value }); address.blur(); }
    if (e.key === "Escape") { address.value = state.address || ""; address.blur(); send("focus-page"); }
  });
  address.addEventListener("blur", () => { address.value = state.address || ""; });

  addEventListener("keydown", (e) => {
    const mod = e.ctrlKey || e.metaKey;
    const key = (e.key || "").toLowerCase();
    if (e.altKey && key === "arrowleft") { e.preventDefault(); send("back"); }
    else if (e.altKey && key === "arrowright") { e.preventDefault(); send("forward"); }
    else if (mod && e.shiftKey && key === "t") { e.preventDefault(); send("reopen-tab"); }
    else if (mod && key === "t") { e.preventDefault(); send("new-tab"); }
    else if (mod && key === "w") { e.preventDefault(); send("close-tab"); }
    else if (mod && key === "l") { e.preventDefault(); window.__focusAddress(); }
    else if (mod && key === "f") { e.preventDefault(); openFind(); }
    else if (mod && key === "d") { e.preventDefault(); send("favorite"); }
    else if (mod && key === "r") { e.preventDefault(); send("reload"); }
    else if (key === "f11") { e.preventDefault(); send("fullscreen"); }
    else if (mod && e.shiftKey && key === "b") { e.preventDefault(); send("toggle-bookmarks-bar"); }
    else if (e.altKey && e.shiftKey && key === "d") { e.preventDefault(); send("duplicate-tab"); }
    else if (mod && key === "o") { e.preventDefault(); send("open-file"); }
    else if (mod && e.shiftKey && key === "n") { e.preventDefault(); send("incognito"); }
    else if (mod && key === "n") { e.preventDefault(); send("new-window"); }
    else if (mod && key === "j") { e.preventDefault(); openDownloads(); }
    else if (mod && key === "h") { e.preventDefault(); openList("history"); }
    else if (mod && key === "s") { e.preventDefault(); send("save-page"); }
    else if (mod && key === "u") { e.preventDefault(); send("view-source"); }
    else if (key === "f5") { e.preventDefault(); send("reload"); }
    else if (mod && (key === "+" || key === "=")) { e.preventDefault(); send("zoom-in"); }
    else if (mod && key === "-") { e.preventDefault(); send("zoom-out"); }
    else if (mod && key === "0") { e.preventDefault(); send("zoom-reset"); }
    else if (mod && key === "tab") { e.preventDefault(); send(e.shiftKey ? "prev-tab" : "next-tab"); }
    else if (mod && key === "p") { e.preventDefault(); send("print"); }
  });
</script>
</body></html>"##;
