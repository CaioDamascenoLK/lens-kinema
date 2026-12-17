# Lens Kinema

**Kinema by Lens**: edição de vídeo e motion graphics no mesmo app, sem pular de programa.

O Lens Kinema junta os dois "andares" do trabalho com vídeo:

- **Edição**: timeline multitrilha, cortes e trims, cor com scopes, mixer de áudio, títulos,
  legendas e exportação (o lado "Premiere").
- **Motion**: composições, camadas, keyframes, mais de 300 efeitos, expressões em JavaScript,
  câmeras e luzes 3D (o lado "After Effects").

Você troca de andar no seletor do topo. No Motion, o botão **Enviar pra Edição** renderiza a
composição aberta (ProRes, com qualidade e transparência) e coloca o clipe direto na timeline, no
ponto da agulha. Se não tiver sequência aberta, ele cria uma nova a partir do clipe.

## Baixar

Cada push na `main` gera o app pro Windows na aba **Actions** (artefato
`lens-kinema-windows-x64`). Uma tag `v*` (ex.: `v0.1.0`) publica uma Release com o zip.

## Compilar

Precisa do Rust estável (1.95 ou mais novo).

```
cargo run -p lens-kinema --release
```

O primeiro build é demorado: são mais de um milhão de linhas de Rust nos dois motores.

## Como o código é organizado

```
app/     o app Lens Kinema: janela, barra estilo Mac, os dois andares e a ponte entre eles
film/    motor de edição (vindo do FilmCraft), crates kinema-film-*
fx/      motor de motion (vindo do EffectCraft), crates kinema-fx-*
```

- `app/src/shell.rs`: a janela, a barra de ferramentas e a troca de andares.
- `app/src/bridge.rs`: a ponte Motion → Edição (com testes).
- `app/src/engines.rs`: a ponte ligada aos motores de verdade.
- `app/src/theme.rs`: o visual estilo macOS.

Os motores vieram do FilmCraft e do EffectCraft (MIT OR Apache-2.0). Veja `CREDITS.md` e `NOTICE`.

## Licença

MIT OR Apache-2.0, à sua escolha.
