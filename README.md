# booklib-rs

Reimplementación desde cero (*clean-room*) en **Rust + WebView2** (Windows) / **WebKitGTK** (Linux) de un gestor portable de biblioteca de audiolibros, con ventana integrada de **Portal Web de Cuenta ("Mi Cuenta Web")** para navegar tu cuenta y contenidos directamente dentro de la app sin dejar archivos residuales en el sistema.

## Arquitectura 100% Portable

Todos los datos se guardan junto al ejecutable — nada se escribe en `%APPDATA%`, `%LOCALAPPDATA%`, Registro de Windows ni `~/.config`:

```text
booklib-rs.exe  (o booklib-rs en Linux)
├── data/
│   ├── library.db                  # Base de datos SQLite embebida (sin DLLs externas)
│   ├── profiles.enc                # Perfiles y tokens cifrados con AES-256-GCM
│   ├── vault.key                   # Clave local portable del almacén
│   ├── settings.json               # Preferencias de descarga y sincronización
│   ├── covers/                     # Portadas cacheadas (<ASIN>.jpg)
│   ├── webview2/                   # Perfil aislado de Edge WebView2 / WebKitGTK (cookies y caché)
│   └── logs/                       # Registros diarios (booklib-YYYY-MM-DD.log)
└── dw/
    ├── <Titulo>_<ASIN>_Stereo.m4b
    ├── content_metadata_<ASIN>.json
    ├── <ASIN>.json
    └── series_titles_<SERIES_ASIN>.json
```

## Funcionalidades Principales

- **OAuth 2.0 + PKCE (S256)** con ventana WebView integrada que captura automáticamente el código de `/ap/maplanding` (más respaldo manual de URL) para los 11 mercados (`us`, `uk`, `de`, `fr`, `ca`, `it`, `au`, `in`, `jp`, `es`, `br`).
- **Registro, renovación automática y baja de dispositivo** (`/auth/register`, `/auth/token`, `/auth/deregister`) con firma criptográfica **ADP (`SHA256withRSA:1.0`)**.
- **Sincronización incremental y completa** de biblioteca (`/1.0/library`), consulta de partes de audiolibros multiparte (`/1.0/catalog/products/{asin}`) y descarga de portadas hacia SQLite local.
- **Descarga, procesamiento AAXC → M4B en Rust puro y exportación JSON**: solicitud de licencia (`/1.0/content/{asin}/licenserequest`), decodificación de voucher AES-128-CBC, descarga por streaming con progreso y cancelación, desencriptado de contenedores ISO BMFF `.aaxc` a `.m4b` con detección `_Mono`/`_Stereo` y exportación de capítulos, producto y series (`series_titles_<SERIES_ASIN>.json`) en `dw/`.
- **Ventana Extra — Mi Cuenta Web**: abre una ventana WebView secundaria dentro del mismo proceso apuntando directamente a tu biblioteca o inicio web de Audible (`https://www.audible.<dominio>/library/titles`) con barra flotante de navegación y sesión aislada en `data/webview2/`.

## Requisitos y Compilación

### Windows (`x86_64-pc-windows-msvc`)
- **En tiempo de ejecución**: no requiere instalar DLLs externas (SQLite se compila estáticamente y TLS usa `rustls-tls` en Rust puro). Solo necesita **Microsoft Edge WebView2 Runtime**, preinstalado en Windows 10 y 11.
- **Para compilar localmente**: [Rust (rustup)](https://rustup.rs) + **Visual Studio Build Tools** (*Desarrollo para el escritorio con C++*).
```powershell
cargo build --release
# Binario portable en: target\release\booklib-rs.exe
```

### Linux (`x86_64-unknown-linux-gnu`)
- **Dependencias del sistema** (Ubuntu/Debian):
```bash
sudo apt-get update
sudo apt-get install -y build-essential pkg-config libgtk-3-dev libwebkit2gtk-4.1-dev libsoup-3.0-dev
cargo build --release
# Binario portable en: target/release/booklib-rs
```
