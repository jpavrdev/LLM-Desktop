---
name: relatorio-html
description: Gerar relatórios, comparativos, planos ou documentos formatados como arquivos HTML prontos para abrir no navegador e salvar em PDF. Use quando o usuário pedir um relatório, um documento bem formatado ou um arquivo para imprimir.
---

# Relatório em HTML

## Quando usar

- O usuário quer um relatório, plano, comparativo ou outro documento em arquivo.
- O usuário quer "salvar em PDF": gere o HTML e explique como salvar em PDF pelo navegador.

## Passos

1. Entenda o pedido. Se faltar informação essencial, pergunte com `ask_user`. Se o conteúdo vier de arquivos da pasta de trabalho, leia com `read_file` antes de escrever.
2. Organize o conteúdo: título, resumo, seções com subtítulos, tabelas e listas.
3. Gere o HTML completo com `write_file`, em um único arquivo, dentro da pasta de trabalho. Nome: `relatorio-<assunto>.html`.
4. Confira com `read_file` que o arquivo foi gravado e diga o caminho.

## Estrutura do HTML

- `<!DOCTYPE html>`, `<html lang="pt-BR">`, `<meta charset="utf-8">` e título.
- CSS no próprio arquivo (sem recursos externos), com variáveis de cor, fonte do sistema, `max-width` de 800px e regras de impressão (`@media print`) que evitam quebra de página dentro de tabelas.
- Sumário com âncoras no topo, quando o documento tiver mais de três seções.
- Tabelas com cabeçalho destacado e bordas leves.
- Data e fonte dos dados no fim.

## Regras

- Não invente dados: use só o que o usuário forneceu ou o que está nos arquivos. Quando faltar um número, escreva "não informado".
- Escreva em português do Brasil, em parágrafos curtos.
- Ao terminar, informe o caminho do arquivo e como abrir: dois cliques no arquivo; para PDF, Ctrl+P e "Salvar como PDF".
