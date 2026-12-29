import pank/config as c
import providers/agy/catalog as agy
import providers/claude/catalog as claude
import providers/codex/catalog as codex
import providers/deepseek/catalog as deepseek
import providers/openai/catalog as openai

pub fn providers(saved: List(c.SavedCatalog)) -> List(c.ProviderCatalog) {
  [
    codex.catalog(saved),
    openai.catalog(saved),
    deepseek.catalog(saved),
    claude.catalog(saved),
    agy.catalog(saved),
  ]
}
