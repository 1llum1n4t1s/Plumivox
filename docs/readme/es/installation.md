# Instalación

## Windows: instalar con Setup (recomendado)

1. Descarga y ejecuta [PlumivoxApp-win-Setup.exe](https://plumivox-updates.kagayoi.com/velopack/PlumivoxApp-win-Setup.exe). Se instala por usuario y no requiere derechos de administrador. Setup está firmado digitalmente por el autor (`Open Source Developer Yuichiro Shinozaki`).
2. Se instala en `%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe` y, si las CLI `claude` y `codex` están en el PATH, registra automáticamente el servidor MCP `plumivox` (argumento `--stdio`) en Claude Code (por usuario) y en Codex. Si no se encontraron las CLI, instálalas más tarde; el registro se realiza en tu próximo inicio de sesión o al iniciar Plumivox desde el menú Inicio.
3. Sigue la guía en pantalla que aparece justo después de la instalación: ejecuta `"%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe" --setup` en un terminal para completar la [configuración inicial](initial-setup.md), que incluye iniciar sesión en X en Chrome. Claude Code y Codex podrán usar Plumivox desde las nuevas sesiones.

## Instalar como plugin (macOS / método heredado)

Usa este método en macOS (Apple Silicon) hasta que comience la distribución de Setup; también sigue funcionando en Windows.

Instala desde el último commit de `main` del repositorio de GitHub. No hace referencia a tu clon de desarrollo y no está fijado a una etiqueta ni a un SHA de commit.

```powershell
codex plugin marketplace add https://github.com/1llum1n4t1s/Plumivox.git --ref main
codex plugin add plumivox@plumivox-local
```

`plumivox-local` es el identificador del marketplace. Como el plugin incluye `dist/plumivox.exe` para Windows x64 y `dist/plumivox` (ARM64) para los Mac con Apple Silicon, no necesitas instalar dependencias ni añadir ajustes de MCP manualmente. La CI de desarrollo guarda los artefactos verificados en Cloudflare R2; el [procedimiento de almacenamiento y obtención de artefactos](../../distribution.md) es para desarrolladores, y los usuarios del plugin no necesitan ningún ajuste de R2.

Para actualizar, obtén el estado más reciente de `main` y reinicia Codex para cargarlo. Comprueba la versión en `installed` dentro de la lista; no vuelvas a ejecutar `add` para un plugin ya instalado.

```powershell
codex plugin marketplace upgrade plumivox-local
codex plugin list --marketplace plumivox-local --json
```

Para saber cómo registrar y actualizar desde GitHub, consulta la [documentación de plugins de Codex](https://developers.openai.com/plugins/build/plugins#add-a-marketplace-from-the-cli).

## Actualizaciones y desinstalación (Setup de Windows)

Las actualizaciones son automáticas. Mientras el servidor MCP está en ejecución, descarga las nuevas versiones desde R2 (`https://plumivox-updates.kagayoi.com/velopack/`) y las aplica al iniciar sesión en el equipo, solo cuando Plumivox no está en ejecución; si lo está, la actualización espera al siguiente inicio de sesión y no se fuerza el cierre de nada. El firmante se verifica antes de aplicar. Para desactivar las actualizaciones automáticas, establece `%LOCALAPPDATA%\Kagayoi\Plumivox\app-update\app-update.json` en `{"auto_update": false}`. La actividad se registra en `app-update.log`, en la misma carpeta.

Para desinstalar, selecciona Plumivox en Configuración > Aplicaciones. Esto elimina únicamente los registros de `plumivox` en Claude Code y Codex que apuntan a esta instalación y el registro de actualización al iniciar sesión. La carpeta de datos de ajustes y perfiles (`%LOCALAPPDATA%\Kagayoi\Plumivox`, que incluye los perfiles dedicados de Chrome) se conserva, y también el servidor `plumivox` en Toolport, que debes eliminar tú mismo. Para quitar solo los registros de antemano, revisa el plan con `plumivox.exe --uninstall-setup` y ejecútalo con `--uninstall-setup --apply`.

## Migrar del plugin a Setup

Setup sustituye un registro `plumivox` del mismo nombre que apunte al `dist` del plugin antiguo o similar por otro que apunte a la ubicación de instalación. El servidor MCP que proporciona el propio plugin (`plumivox@plumivox-local`) es un registro distinto, así que, para evitar que Plumivox se inicie por dos vías, desactívalo o elimina el plugin: en Codex añade `enabled = false` como se muestra abajo (o elimina el plugin); en Claude Code, desactívalo o desinstálalo desde `/plugin`. Codex da prioridad a un registro del mismo nombre sobre el MCP del plugin, pero Claude Code puede iniciar ambos.

Setup nunca modifica los ajustes de Codex o Claude Code ni los registros de Toolport; solo avisa (en la guía que se muestra al iniciar Plumivox, en `app-update.log` y como `legacyPlugins` en `app-update\setup-registration.json`).

## Usar Plumivox mediante Toolport

Puedes registrar solo el servidor MCP en Toolport. Plumivox no modifica los registros de Toolport, así que añade tú mismo este servidor stdio. No uses un clon de desarrollo ni una caché de instalación con versión.

- Nombre: `plumivox`
- Comando: versión Setup: `%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe` (expandido; `current` se mantiene igual entre actualizaciones; no copies el ejecutable a otro sitio, porque una copia nunca se actualiza). Versión plugin: `<fetched root>/dist/plumivox.exe` (Windows) o `<fetched root>/dist/plumivox` (macOS), donde la raíz la muestra `codex plugin marketplace list` para `plumivox-local`
- Argumentos: `--stdio`
- Directorio de trabajo: tu directorio personal
- Tiempo de espera de solicitud: 300000 milisegundos (las lecturas del navegador pueden tardar)

Actívalo en el perfil de Toolport que usa Codex, confirma las 9 herramientas con `toolport_search_tools` usando `server="plumivox"`, llama a `list_accounts` y después desactiva la conexión directa. Para la versión plugin, mantén el plugin activado por su skill de configuración y añade esto al `config.toml` de Codex; luego reinicia Codex:

```toml
[plugins."plumivox@plumivox-local".mcp_servers.plumivox]
enabled = false
```

Para actualizar la versión plugin, desactiva primero `plumivox` en Toolport para que el ejecutable no quede bloqueado, ejecuta `codex plugin marketplace upgrade plumivox-local` y vuelve a activarlo.

### Omitir el registro directo (versión Setup)

Por cliente (Claude Code `~/.claude.json`, Codex `~/.codex/config.toml`), Setup omite el registro directo solo cuando la puerta de enlace de Toolport está registrada y existe, y el registro de Toolport tiene un servidor activado en los perfiles de esa puerta de enlace cuyo `command` tiene como nombre de archivo (sin distinguir mayúsculas y sin `.exe`) `plumivox` y se inicia con `--stdio`. Cuando no se puede determinar, Setup registra directamente. Setup nunca vuelve a añadir clientes que eliminaste ni servidores que desactivaste en Toolport, y nunca elimina registros directos: si añadiste Toolport más tarde, elimínalos con `codex mcp remove plumivox` y `claude mcp remove plumivox --scope user`.

Si ese servidor de Toolport inicia un ejecutable distinto del de este Setup (un `dist` de un plugin antiguo, una copia, etc.), Setup sigue omitiendo el registro directo, pero avisa en la guía de inicio y en `app-update.log`. Apunta el comando a `%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe`; el aviso desaparece en el siguiente inicio. En Codex, es el registro directo el que suprime el MCP del plugin antiguo, así que, si Setup lo omite y el plugin antiguo sigue activado, Plumivox puede iniciarse dos veces; desactiva o elimina el plugin.

Establece `mcp_registration` en `app-update\app-update.json` dentro de la carpeta de datos:

| Valor | Comportamiento |
|---|---|
| `auto` (predeterminado) | Se omite cuando Toolport sirve Plumivox. |
| `direct` | Registra siempre directamente. |
| `off` | Nunca añade registros automáticamente; la desinstalación sigue eliminándolos. |
