# Soranix nativo para Linux

Soranix está escrito en Rust. Usa GTK 3 y Cairo para dibujar los controles y GStreamer para reproducir audio. GTK interpreta el CSS de los controles nativos. El ejecutable incluye los seis archivos de [skins](crates/soranix-native/assets/skins/CREDITS.txt) y funciona sin navegador, WebKit ni JavaScript.

## Compilación

Instala Rust estable, un compilador de C, pkg-config y los paquetes de desarrollo de GTK 3 y GStreamer 1.0. Para reproducir audio necesitas los complementos de GStreamer de tu distribución, entre ellos los grupos base y good. Los formatos disponibles dependen de los códecs instalados.

Desde la raíz del proyecto ejecuta

```sh
cargo run --locked
cargo test --locked --workspace
```

Para iniciar una cola desde la terminal usa `cargo run --locked -- pista1.wav pista2.flac`.

## Uso

Arrastra el triángulo inferior derecho para ajustar la biblioteca, la lista de reproducción, el visualizador o el panel de la canción actual. En el reproductor principal, el triángulo mantiene las proporciones. La aplicación guarda las dimensiones al salir. Haz clic derecho en el reproductor y elige **Settings → Reset windows to default** para recuperar la distribución inicial. La primera vez que se abre la versión de siete ventanas, se restablece la distribución de la vista previa anterior.

- **Open files** abre uno o más archivos. Cada selección reemplaza la cola.
- **Open stream** acepta una URL directa de audio HTTP o HTTPS. Se muestra el nombre del servidor sin parámetros. El reproductor no guarda la URL.
- **PL** muestra la lista de reproducción. **EQ** abre el ecualizador de diez bandas cuando está disponible el complemento de GStreamer. Los botones de reproducción aleatoria y repetición controlan la cola.
- Al cerrar la ventana se guardan el skin, el volumen, el balance, el ecualizador y las opciones de la cola en `$XDG_CONFIG_HOME/soranix-native/settings.json` o en `~/.config/soranix-native/settings.json`.

En el reproductor principal, el título largo se desplaza automáticamente. Pulsa el reloj para alternar entre el tiempo transcurrido y el restante. Un clic en el analizador cambia entre barras, osciloscopio y pantalla apagada. El doble clic muestra u oculta el visualizador grande. El botón derecho permite elegir el modo directamente.

Los controles verticales **O A I D V** abren los ajustes, alternan la opción de mantener las ventanas encima, muestran la información de la canción, cambian entre tamaño normal y doble y abren el menú del analizador.

Por defecto, **X** mantiene la reproducción en segundo plano. En la bandeja del sistema, selecciona **Show Soranix** para recuperar las ventanas o **Exit** para cerrar la aplicación. Sin una bandeja disponible, el reproductor queda minimizado en la barra de tareas. Desactiva **Settings → Close to tray** para que la X cierre la aplicación.

Al minimizar la ventana principal también se minimizan los paneles visibles. Al restaurarla, los paneles que habías cerrado siguen cerrados. En X11, cada panel conserva su posición al volver a abrirlo.

En **Now Playing**, **Cover art** y **Video** se excluyen mutuamente. El vídeo está disponible para pistas compatibles de YouTube Music y utiliza un flujo independiente de hasta 480p. Requiere yt-dlp y un decodificador de vídeo de GStreamer. Al desactivar **Lyrics**, la imagen ocupa el espacio disponible. Al apagar la portada y el vídeo, las letras se expanden.

Las letras pueden proceder del servicio o de un archivo local `.lrc`. **Search** permite revisar y enviar a LRCLIB el título y el artista. Ajusta la sincronización en pasos de 0,1 segundos con las flechas. **Sync** restablece el desfase y **Theme** cambia el color del texto.

**Comments** abre una ventana con comentarios públicos de YouTube o SoundCloud. Puedes filtrar los comentarios cargados. La publicación en SoundCloud requiere una sesión válida. YouTube funciona en modo de lectura.

En Navidrome, la barra lateral muestra las canciones, los álbumes y los artistas favoritos, además de accesos directos a las primeras 50 listas. **Playlists** abre la lista completa. Las miniaturas se solicitan a medida que las filas aparecen en pantalla.

## Alcance de la migración

La biblioteca permite buscar canciones, consultar favoritos y volver a las pistas recientes. Puedes arrastrar archivos de audio, carpetas y skins de Winamp (`.wsz`) a la aplicación.

El selector incluye el reproductor local, Navidrome (Subsonic), Plex, Radio, TuneIn, SoundCloud, Pandora, YouTube Music y Spotify. Los datos de acceso se mantienen durante la sesión. Para un servidor Navidrome privado puedes elegir un certificado de confianza en formato PEM. En ese caso el reproductor utiliza un intermediario HTTP local para reproducir el audio con la confianza configurada para esa conexión.

La versión preliminar utiliza un analizador de espectro nativo. Quedan pendientes MilkDrop, el chat, la edición de letras y parte de los ajustes y traducciones.

## Ventanas y controles

Haz doble clic en una barra de título para plegar o desplegar la ventana. En X11, al arrastrar el reproductor se mueven también las ventanas que tocan su borde y las conectadas a ellas. Arrastra cualquier otra ventana para separarla. Con Wayland, el compositor controla el movimiento y el posicionamiento de las ventanas.

En el reproductor, las teclas Z, X, C, V y B corresponden a anterior, reproducir, pausa, detener y siguiente. La barra espaciadora alterna reproducción y pausa. Las flechas horizontales saltan cinco segundos y las verticales ajustan el volumen en pasos del 5 %. Pulsa S para el orden aleatorio, R para la repetición y L para abrir música.

## YouTube Music y Spotify en pruebas

En **YouTube Music**, escribe la consulta y pulsa Intro. Puedes filtrar la lista por canciones, vídeos, álbumes, artistas o listas de reproducción. **Discover new music** muestra novedades, mezclas y listas públicas con portadas. Haz doble clic para reproducir o usa **Enqueue** para añadir canciones a la cola. Los favoritos y el historial de este servicio se guardan en el equipo. No hay inicio de sesión ni recomendaciones de una cuenta privada.

El reproductor usa GStreamer. Si el servicio no devuelve una dirección de audio pública, intenta resolverla con yt-dlp. La AppImage incluye el módulo de yt-dlp y requiere Python 3 compatible en `/usr/bin/python3` para este paso. Al compilar desde el código fuente puedes instalar yt-dlp o crear el módulo con `crates/soranix-native/tools/bundle-resolver.sh /ruta/a/site-packages /ruta/al/binario/soranix-yt.pyz`, junto al ejecutable. Las restricciones del servicio pueden impedir la reproducción.

El menú del reproductor permite importar skins clásicas y abrir su carpeta. El visualizador ofrece los 17 efectos de la interfaz clásica en Cairo. Haz clic derecho para elegir uno. Los ajustes permiten superponer letras sincronizadas y comentarios. No se incluye el motor WebGL de MilkDrop. Los atajos globales usan X11. La bandeja requiere AppIndicator y la reducción de volumen durante llamadas detecta flujos de audio con rol de teléfono mediante pactl.

Spotify sigue usando un reproductor externo con controles MPRIS cuando está disponible. Su audio no pasa por el ecualizador ni por el visualizador nativo.

- **Spotify** usa [OAuth con PKCE](https://developer.spotify.com/documentation/web-api/tutorials/code-pkce-flow). Registra [la dirección de retorno](https://developer.spotify.com/documentation/web-api/concepts/redirect_uri) `http://127.0.0.1:8888/` en tu aplicación de Spotify. Introduce el identificador público de cliente y completa la autorización en el navegador. Se solicita permiso de lectura de la biblioteca para **Liked Songs**. La vista muestra la primera página de canciones guardadas o resultados.

Para compilar el ejecutable optimizado y ejecutar las pruebas habituales usa

```sh
cargo build --release --locked -p soranix-native
cargo test --locked -p soranix-core -p soranix-native
```

Las pruebas de integración marcadas como ignoradas necesitan un entorno de audio de prueba o un servidor Subsonic de prueba con HTTPS. La prueba public_catalog consulta el catálogo público de YouTube Music y necesita acceso a Internet.
