# Opciones de línea de comandos

Las opciones de `plumivox.exe` (`plumivox` en macOS). Sin opciones, al iniciarlo desde un terminal la instalación con Setup muestra la guía de primeros pasos; en caso contrario, se ejecuta el servidor MCP stdio.

| Opción | Finalidad |
| --- | --- |
| `--stdio` | Ejecuta el servidor MCP stdio (lo usan Claude Code y Codex) |
| `--setup [options]` | Registra una cuenta de X de forma interactiva (nombre del ajuste, cuenta predeterminada, nombre de usuario de X) |
| `--login [--account NAME]` | Abre Chrome con el perfil dedicado de la cuenta para que inicies sesión en X manualmente (espera hasta que cierres la ventana; en macOS, hasta que cierres Chrome con Cmd+Q) |
| `--post-guard status` o `clear [--account NAME \| --user NAME]` | Consulta y levanta la pausa de publicación |
| `--rejection-log on [--days N] \| off \| status \| show \| clear` | Registro local limitado en el tiempo del texto de rechazo de X con datos censurados (desactivado por defecto) |
| `--update-apply` | Aplica una actualización descargada cuando no hay otro proceso de Plumivox en ejecución (se ejecuta al iniciar sesión) |
| `--uninstall-setup [--apply]` | Elimina los registros de la instalación con Setup (revisa primero el plan y luego añade `--apply`) |
| `--version` | Muestra la versión |
| `--help` | Muestra el uso en tu idioma |

Opciones de `--setup`:

| Opción | Finalidad |
| --- | --- |
| `--check` | Comprueba localmente los ajustes, la carpeta del perfil y la ubicación de Chrome. Chrome no se inicia y no hay acceso a la red |
| `--login` / `--no-login` | Inicia sesión justo después de añadir la cuenta, o solo muestra cómo (predeterminado: preguntar) |
| `--settings-path <path>` | Usa este archivo de ajustes (una ruta absoluta sin enlaces; la carpeta de instalación de Setup se rechaza) |
| `--account <name>` | Nombre del ajuste que se añadirá (predeterminado `main`) |
| `--default-account <name>` | Cuenta predeterminada que se registrará al añadir |
| `--set-default-account <name>` | Cambia solo la cuenta predeterminada |

Códigos de salida: `--login` devuelve 0 (sesión iniciada como el usuario configurado), 1 (fallo o sin sesión iniciada), 2 (argumentos no válidos), 3 (una cuenta distinta, o no se pudo verificar). `--post-guard clear` necesita un terminal interactivo donde escribas el nombre mostrado (o `all`): 0 éxito, 1 error de almacenamiento o una publicación en curso, 2 argumentos no válidos, no es un terminal o la entrada no coincide. Un ajuste cuyo nombre contiene el nombre de usuario de X se guarda como `<user>` y debe levantarse con `--user`. `plumivox --post-guard`, `--rejection-log` y el servidor MCP deben compartir `PLUMIVOX_STATE_DIR`. El idioma de la interfaz sigue a `PLUMIVOX_LANGUAGE` y después a tu sistema operativo (nueve idiomas; el texto de las herramientas MCP permanece en inglés).

Plumivox ya no tiene las opciones del proxy gestionado (`--proxy-daemon`, `--relay-log`, `--prepare-key`, `--private-key-path`, `--api-key`); se rechazan como argumentos desconocidos.
