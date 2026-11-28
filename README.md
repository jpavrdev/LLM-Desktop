# GLM Desktop

Aplicativo de desktop para Windows, escrito em Rust, que conversa com os modelos GLM da Z.ai
e trabalha nos arquivos do computador. A interface e o conjunto de recursos foram inspirados
no Claude Desktop.

## O que ele faz

- conversa com o GLM em streaming, com Markdown, código e histórico salvo no computador
- anexa arquivos à conversa: texto, PDF, Word (.docx), PowerPoint (.pptx) e Excel (.xlsx)
- lê, cria e edita arquivos dentro de uma pasta de trabalho escolhida pelo usuário
- roda comandos PowerShell na pasta de trabalho, por exemplo para executar scripts Python
- segue skills no formato do Claude (uma pasta com um `SKILL.md`)
- abre um navegador ao lado da conversa, em que o assistente abre sites, lê páginas, clica
  em links e preenche formulários
- mostra o uso do plano da Z.ai: limites da janela de 5 horas e da semana, quando reiniciam
  e quantos tokens já foram usados hoje e nos últimos 7 dias
- escolha de modelo, de nível de raciocínio e de modo de permissão, na barra de status

## Instalação

Ainda não há executável pronto para baixar. Para usar, compile o projeto. Leva uns minutos
na primeira vez.

### O que precisa

- Windows 10 ou Windows 11
- Rust, instalado pelo [rustup](https://rustup.rs)
- Ferramentas de compilação da Microsoft ("Desenvolvimento de desktop com C++" no Visual
  Studio Build Tools). O instalador do Rust avisa se estiverem faltando
- WebView2 Runtime. O Windows 11 já vem com ele
- uma chave da API da Z.ai, criada no painel da Z.ai em API Keys

Atenção ao Smart App Control. Com ele ligado, o Windows bloqueia qualquer programa compilado
no próprio computador, e o GLM Desktop não abre. Para rodar é preciso desligá-lo em
Segurança do Windows, em Controle de aplicativos e navegador. A Microsoft avisa que, depois
de desligado, o recurso pode não voltar a ligar sem reinstalar o Windows.

### Compilar

```
git clone https://github.com/jpavrdev/LLM-Desktop.git
cd LLM-Desktop
cargo build --release
```

O executável fica em `target\release\glm-desktop.exe`. Para abrir o programa:

```
.\target\release\glm-desktop.exe
```

Se a pasta do projeto for sincronizada por um serviço de nuvem como o OneDrive, prefira
clonar em uma pasta fora da sincronização, ou aponte a variável de ambiente `CARGO_TARGET_DIR`
para uma pasta fora dela. A compilação gera vários GB de arquivos temporários.

### Primeiro uso

Na primeira vez o programa abre em Configurações. Cole a chave da API da Z.ai. A chave fica
escondida por padrão; o ícone do olho a mostra e o botão ao lado a copia.

Para tarefas com arquivos, escolha uma pasta de trabalho no painel esquerdo. As ferramentas de
arquivo só leem e alteram o que está dentro dela. Os comandos que o assistente roda não têm esse
limite: quem os controla é o modo de permissão.

## Como usar

### Atalhos

| Tecla | Ação |
|---|---|
| Enter | envia a mensagem |
| Shift+Enter | quebra linha |
| Ctrl+Enter | aprova a ação que estiver pendente, com o campo vazio |
| Ctrl+Enter | coloca a mensagem na fila, com o assistente trabalhando |
| 1 a 5 | escolhe uma opção do menu Modo, com ele aberto |
| Enter | abre o endereço digitado na barra do navegador |

### Barra de status

Fica abaixo da caixa de mensagem, na ordem modelo, nível do raciocínio, modo e uso do plano.
Cada item abre um menu.

O nível do raciocínio controla quanto o modelo pensa antes de responder: Leve, Médio, Alto
(padrão) e Máx. Níveis altos demoram mais e consomem mais do plano.

O modo de permissão controla quanto o assistente decide sozinho:

| Modo | Comportamento |
|---|---|
| Automático (padrão) | grava arquivos e clica em páginas sem perguntar. Pergunta antes de comandos que parecem destrutivos e antes de enviar formulários |
| Manual | pergunta antes de qualquer alteração |
| Aceitar edições | cria e edita arquivos sem perguntar. Comandos e ações em sites ainda perguntam |
| Planejamento | primeiro lê e apresenta um plano, e só altera depois da aprovação |
| Ignorar permissões | nunca pergunta |

A detecção de comandos destrutivos no modo Automático usa uma lista de palavras-chave, não
uma análise do comando. "Ignorar permissões" só liga depois de uma confirmação. O modo vale
enquanto o programa estiver aberto e volta a Automático na próxima vez.

Em qualquer modo, o botão à direita da caixa de mensagem interrompe o que estiver rodando.

### Navegador

O botão do globo abre o navegador ao lado da conversa. Ele também abre sozinho quando o
assistente usa um site. A barra tem voltar, avançar, recarregar, o campo de endereço e um
botão para abrir a página no navegador do computador.

## Skills

Uma skill é uma pasta com um arquivo `SKILL.md`:

```markdown
---
name: minha-skill
description: O que ela faz e quando usar. O modelo lê isso para decidir se carrega a skill.
---

Instruções em Markdown. Podem mandar rodar scripts que estão na mesma pasta.
```

Coloque em `%APPDATA%\glm-desktop\skills\minha-skill\SKILL.md` e reabra o programa. Só o nome
e a descrição entram no prompt; o resto é carregado quando o modelo chama `load_skill`.

## Dados e privacidade

| Local | Conteúdo |
|---|---|
| `%APPDATA%\glm-desktop\config.json` | chave da API, endereço, modelo, nível do raciocínio e pasta de trabalho |
| `%APPDATA%\glm-desktop\conversations\` | uma conversa por arquivo JSON |
| `%APPDATA%\glm-desktop\skills\` | skills do usuário |
| `%APPDATA%\glm-desktop\browser\` | logins e cookies dos sites visitados |

A chave fica em texto puro no `config.json`. Não compartilhe esse arquivo.

As mensagens, o conteúdo dos arquivos lidos e o texto das páginas visitadas vão para a Z.ai,
que é quem executa o modelo.

## Estrutura do projeto

```
src/
  main.rs       abre a janela
  agent.rs      loop do agente: chama o modelo, roda as ferramentas, repete
  api.rs        cliente da API com streaming
  sse.rs        leitor do formato de streaming
  browser.rs    comandos do navegador e os scripts que agem na página
  tools.rs      ferramentas de arquivo, comando e navegador
  usage.rs      limites e consumo do plano
  skills.rs     carrega as skills
  extract.rs    extrai texto de PDF, DOCX, PPTX, XLSX e texto
  model.rs      conversas, turnos e blocos de conteúdo
  store.rs      salva e carrega conversas
  config.rs     configurações
  ui/
    mod.rs          estado do aplicativo
    shell.rs        barra do topo, conversa, caixa de mensagem
    chat_view.rs    mensagens, etapas, cartões de pedido
    browser.rs      navegador embutido (WebView2)
    bottom_bar.rs   barra de status e menus
    sidebar.rs      lista de conversas e pasta de trabalho
    settings.rs     janela de Configurações
    usage_view.rs   anel de uso e card de limites
    md.rs           renderização de Markdown
    icons.rs, theme.rs
skills/        skills que acompanham o programa
scripts/       utilitários de teste
```

O loop do agente roda em uma thread separada da interface e se comunica com ela por um canal.
O navegador é um WebView2 preso a um retângulo da janela; o agente manda comandos para a
thread da interface e espera a resposta.

## Testes

```
cargo test                            # testes rápidos, sem rede
cargo test -- --ignored --nocapture   # testes contra a Z.ai de verdade
```

Os testes contra a Z.ai leem a chave do `config.json`, trabalham numa pasta temporária e
gastam cota do plano.

## Limitações

- só roda no Windows
- o navegador tem uma aba só e trabalha com o texto da página, sem ver imagens
- páginas não recebem permissões de câmera, localização ou notificações
- não tem ferramenta própria para criar arquivos Word, Excel ou PowerPoint
- não tem conector MCP nem pré-visualização de artefatos
- não há teste automático da interface
