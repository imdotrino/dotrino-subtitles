# dotrino-subtitles

> **Parte del ecosistema [Dotrino](https://dotrino.com).** Dotrino es un ecosistema de aplicaciones centradas en la privacidad de los datos: tu información es tuya, y las decisiones sobre ella también — qué compartes, con quién, cuándo y por qué. Sin anuncios, sin cookies, sin rastreo de datos, sin vender tu identidad a nadie.

Subtítulos traducidos encima de la pantalla, mientras alguien habla. Eliges qué se oye (lo que
suena por una salida de sonido, o un micrófono) y a qué idioma traducir; el audio no sale de tu
computadora.

No trae modelos: se los pide al gestor de modelos de Dotrino
([`dotrino-models`](https://github.com/imdotrino/dotrino-models)), que baja, enciende y apaga
lo que haga falta.

Uso: [wiki.dotrino.com/herramientas/modelos](https://wiki.dotrino.com/herramientas/modelos/).

## Cómo funciona

- **Dos ventanas** (Rust + iced): la de control y la de los subtítulos, transparente, siempre
  encima y sin atrapar el ratón.
- **Audio**: `pactl` lista las entradas y `parec` graba a 16 kHz mono (PulseAudio, o PipeWire
  con `pipewire-pulse`). El «monitor» de una salida es lo que suena por ella.
- **Frases** (`src/segment.rs`): detector de voz por energía con ruido de fondo aprendido. Mientras
  se habla sale un parcial cada segundo; al callarse (600 ms) o a los 8 s, el definitivo.
- **Al gestor, por su socket UNIX** (`src/models.rs`): `POST /ensure` al conectar (baja lo que
  falte), y por cada trozo `POST /tasks/transcribe` + `POST /tasks/translate`. Un trozo a la vez;
  de los parciales atrasados solo se manda el último.
- Ajustes en `$XDG_CONFIG_HOME/dotrino/subtitles.json`.

Medido en una RTX 4060 Ti (Vulkan, whisper large-v3 turbo + Qwen3 4B): ~0,35 s por trozo.

## Desarrollo

```sh
cargo test
cargo run      # DOTRINO_MODELS_BIN=… para arrancar el gestor desde un checkout
```

Los paquetes `@dotrino/*` no están en npmjs: salen del registro de Dotrino. Díselo a npm una vez por máquina:

```bash
npm config set @dotrino:registry https://dotrino-deps.s3.amazonaws.com/npm/
```

Requisitos en tiempo de ejecución: `pactl` y `parec` (paquete `pulseaudio-utils`), y el gestor
(`npm i -g @dotrino/models`). Solo Linux por ahora.
