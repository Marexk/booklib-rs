// Persistent top address bar injected into the OAuth login WebView2 window.
// Displays the live URL at all times with one-click Copy and Capture buttons.
(function () {
  if (window.__booklibOAuthBarInjected) return;
  window.__booklibOAuthBarInjected = true;

  function mount() {
    if (!document.body || document.getElementById("booklib-oauth-bar")) return;

    const bar = document.createElement("div");
    bar.id = "booklib-oauth-bar";
    bar.style.cssText = [
      "position:fixed",
      "top:0",
      "left:0",
      "right:0",
      "z-index:2147483647",
      "display:flex",
      "align-items:center",
      "gap:6px",
      "background:#0f1419",
      "color:#e8eef5",
      "border-bottom:1px solid #f59e0b",
      "padding:6px 8px",
      "font-family:'Segoe UI',system-ui,sans-serif",
      "font-size:12px",
      "box-sizing:border-box"
    ].join(";");

    const input = document.createElement("input");
    input.type = "text";
    input.readOnly = true;
    input.value = window.location.href;
    input.style.cssText = [
      "flex:1",
      "min-width:0",
      "background:#161d26",
      "color:#e8eef5",
      "border:1px solid #2a3545",
      "border-radius:6px",
      "padding:5px 8px",
      "font-family:Consolas,monospace",
      "font-size:11.5px",
      "outline:none"
    ].join(";");
    input.onclick = () => input.select();

    const copyBtn = document.createElement("button");
    copyBtn.textContent = "Copiar URL";
    copyBtn.style.cssText =
      "background:#1d2633;color:#e8eef5;border:1px solid #2a3545;border-radius:6px;padding:5px 9px;cursor:pointer;font-size:11.5px;white-space:nowrap;";
    copyBtn.onclick = () => {
      input.select();
      if (navigator.clipboard && navigator.clipboard.writeText) {
        navigator.clipboard.writeText(input.value).catch(() => document.execCommand("copy"));
      } else {
        document.execCommand("copy");
      }
      copyBtn.textContent = "¡Copiada!";
      setTimeout(() => (copyBtn.textContent = "Copiar URL"), 1400);
    };

    const useBtn = document.createElement("button");
    useBtn.textContent = "Capturar";
    useBtn.style.cssText =
      "background:#f59e0b;color:#0f1419;border:none;border-radius:6px;padding:5px 9px;cursor:pointer;font-size:11.5px;font-weight:600;white-space:nowrap;";
    useBtn.onclick = () => {
      if (window.ipc && window.ipc.postMessage) {
        window.ipc.postMessage(
          JSON.stringify({ cmd: "submit_manual_oauth_url", callback_url: input.value })
        );
      }
    };

    bar.appendChild(input);
    bar.appendChild(copyBtn);
    bar.appendChild(useBtn);
    document.body.prepend(bar);
    document.body.style.paddingTop = "44px";

    const syncUrl = () => {
      if (input.value !== window.location.href) {
        input.value = window.location.href;
      }
    };
    setInterval(syncUrl, 400);
  }

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", mount);
  } else {
    mount();
  }
})();
