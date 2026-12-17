# Créditos

O Lens Kinema existe graças a dois projetos open source do **ArtCraft Team**:

| Pasta | Motor | Origem | Versão de origem |
|---|---|---|---|
| `film/` | Edição (timeline, cortes, cor, áudio, exportação) | [FilmCraft](https://github.com/storytold/filmcraft) | 0.21.1 |
| `fx/` | Motion (composições, camadas, keyframes, efeitos, 3D) | [EffectCraft](https://github.com/storytold/effectcraft) | 0.26.0 |

Os dois são licenciados como MIT OR Apache-2.0. O código foi copiado pra cá e as crates foram
renomeadas (`filmcraft-*` → `kinema-film-*`, `effectcraft-*` → `kinema-fx-*`). Os avisos originais
estão em `film/NOTICE` e `fx/NOTICE`, e os créditos arquivo por arquivo em `ATTRIBUTION.md` de cada pasta.

Os nomes e logos ArtCraft, FilmCraft e EffectCraft são marcas do ArtCraft Team e não fazem parte
da licença aberta; o Lens Kinema não usa eles como marca própria.

O framework `craft-libs` e os forks de `egui`, `winit` e `cpal` do mesmo time são baixados pelo
Cargo direto do GitHub deles (ver `Cargo.toml`).
