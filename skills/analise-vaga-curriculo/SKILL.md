---
name: analise-vaga-curriculo
description: Comparar um currículo com uma vaga (adesão, palavras-chave faltando, ajustes) e preparar o candidato para a etapa. Use quando o usuário mandar uma vaga, um currículo, ou pedir análise de adesão, carta de apresentação ou preparação para entrevista.
---

# Análise de vaga × currículo

## Quando usar

- O usuário envia uma descrição de vaga e um currículo (na conversa ou em PDF/DOCX anexado) e quer saber se a adesão é boa.
- Pede ajustes no currículo para uma vaga, um resumo para o recrutador ou preparação para entrevista.

## Passos

1. **Leia os dois documentos por inteiro antes de opinar.** Se estiverem em arquivos da pasta de trabalho, use `read_file`. Se faltar um deles, peça com `ask_user`.
2. **Levante os requisitos da vaga**: ferramentas, tecnologias, tempo de experiência, formação, idiomas e competências comportamentais. Liste cada um.
3. **Classifique cada requisito** em: atendido (com a evidência do currículo), parcialmente atendido ou sem evidência.
4. **Pontos fortes e lacunas**: diga quais experiências do currículo mais conversam com a vaga e o que está faltando.
5. **Palavras-chave**: compare os termos da vaga com os do currículo e liste os que faltam. Sistemas de triagem (ATS) procuram esses termos.
6. **Ajustes sugeridos**: proponha trocas concretas no currículo para essa vaga, sempre com base no que é verdadeiro no documento. Nunca invente experiência, cargo ou tecnologia que não estejam nele.
7. Se houver pasta de trabalho, salve o resultado em `analise-vaga.md` (ou no nome que o usuário preferir) com `write_file` e diga onde ficou.

## Como escrever

- Português do Brasil, direto, sem elogio genérico.
- Nota de adesão de 0 a 10, com justificativa curta.
- Tabela de requisito × evidência.
- Termine com os três próximos passos mais úteis para o candidato.
