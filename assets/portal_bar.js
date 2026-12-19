// Floating portable navigation bar injected into the embedded Account Web Portal WebView2 window.
(function () {
  if (window.__booklibPortalBarInjected) return;
  window.__booklibPortalBarInjected = true;

  function mountBar() {
    if (!document.body || document.getElementById("booklib-portal-bar")) return;
    const bar = document.createElement("div");
    bar.id = "booklib-portal-bar";
    bar.style.cssText = [
      "position:fixed",
      "bottom:14px",
      "right:14px",
      "z-index:2147483647",
      "display:flex",
      "align-items:center",
      "gap:6px",
      "background:rgba(15,20,25,0.92)",
      "color:#e8eef5",
      "border:1px solid rgba(245,158,11,0.5)",
      "border-radius:999px",
      "padding:6px 10px",
      "font-family:'Segoe UI',system-ui,sans-serif",
      "font-size:12px",
      "box-shadow:0 6px 20px rgba(0,0,0,0.45)",
      "backdrop-filter:blur(6px)"
    ].join(";");

    const mkBtn = (label, onClick) => {
      const b = document.createElement("button");
      b.textContent = label;
      b.style.cssText =
        "background:#1d2633;color:#e8eef5;border:1px solid #2a3545;border-radius:999px;padding:4px 9px;cursor:pointer;font-size:12px;";
      b.onclick = onClick;
      return b;
    };

    const origin = window.location.origin;
    bar.appendChild(mkBtn("←", () => window.history.back()));
    bar.appendChild(mkBtn("→", () => window.history.forward()));
    bar.appendChild(mkBtn("↻", () => window.location.reload()));
    bar.appendChild(mkBtn("Biblioteca", () => (window.location.href = origin + "/library/titles")));
    bar.appendChild(mkBtn("Mi Cuenta", () => (window.location.href = origin + "/account/overview")));
    bar.appendChild(mkBtn("Inicio", () => (window.location.href = origin + "/")));

    document.body.appendChild(bar);
  }

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", mountBar);
  } else {
    mountBar();
  }
})();
