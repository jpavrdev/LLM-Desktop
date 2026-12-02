# GLM Desktop

Aplicativo de desktop para Windows, escrito em Rust, que conversa com os modelos GLM da Z.ai,
com modelos locais e com a IA de outros serviços, e trabalha nos arquivos do computador. A
interface e o conjunto de recursos foram inspirados no Claude Desktop.

## O que ele faz

- conversa com o GLM em streaming, com Markdown, código e histórico salvo no computador
- usa também modelos locais, que rodam no próprio computador por um servidor como o Ollama
  e não consomem o plano
- usa a IA de outro serviço só com a chave dele: OpenAI, Claude, Gemini, DeepSeek, Groq,
  Mistral, OpenRouter, xAI ou qualquer outro compatível
- anexa arquivos à conversa: texto, PDF, Word (.docx), PowerPoint (.pptx) e Excel (.xlsx)
- cola um print com Ctrl+V, e o assistente vê a imagem; arquivo PNG, JPG, GIF e WebP também
  pode ser anexado
- lê arquivos de qualquer pasta do computador e cria e edita arquivos na pasta de trabalho
- roda comandos PowerShell na pasta de trabalho, por exemplo para executar scripts Python
- segue skills no formato do Claude (uma pasta com um `SKILL.md`)
- passa tarefas de leitura a auxiliares: até três trabalham ao mesmo tempo, sem ver a conversa, e
  devolvem só o resultado
- guarda cópia de cada arquivo que o assistente cria ou altera: a conversa mostra a diferença,
  linha a linha, e cada alteração tem um botão para desfazer
- cria artefatos: página HTML, desenho em SVG ou documento em Markdown, que abrem numa
  pré-visualização ao lado da conversa
- abre um navegador ao lado da conversa, em que o assistente abre sites, lê páginas, clica
  em links e preenche formulários
- mostra o uso do plano da Z.ai: limites da janela de 5 horas e da semana, quando reiniciam
  e quantos tokens já foram usados hoje e nos últimos 7 dias
- escolha de modelo, de nível de raciocínio e de modo de permissão, na barra de status
- fixa conversas no topo da lista e avisa quando a conversa está perto do limite de
  contexto do modelo

## Instalação

Ainda não há executável pronto para baixar. Para usar, compile o projeto. Leva uns minutos
na primeira vez.

### O que precisa

- Windows 10 ou Windows 11
- Rust, instalado pelo [rustup](https://rustup.rs)
- Ferramentas de compilação da Microsoft ("Desenvolvimento de desktop com C++" no Visual
  Studio Build Tools). O instalador do Rust avisa se estiverem faltando
- WebView2 Runtime. O Windows 11 já vem com ele
- uma chave da API da Z.ai, criada no painel da Z.ai em API Keys. Só é preciso para os modelos
  GLM; para conversar só com modelos locais, não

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

Na primeira vez o programa abre em Configurações. Para usar os modelos GLM, cole a chave da
API da Z.ai. A chave fica escondida por padrão; o ícone do olho a mostra e o botão ao lado a
copia. Quem quer só modelos locais vai direto em "Gerenciar…", no item Modelos locais. Quem
quer a IA de outro serviço não precisa da chave da Z.ai: feche esta janela e veja a seção
Outras IAs, mais abaixo.

Não é preciso escolher pasta de trabalho. Sem escolha, vale a sua pasta de usuário, e, quando
você não diz onde salvar, os arquivos novos ficam em Documentos. Para escolher outra, clique em
"Pasta de trabalho", no painel esquerdo, ou vá em Configurações.

O assistente lê qualquer pasta do computador sem perguntar. Grava sem perguntar só na pasta de
trabalho; fora dela, pede confirmação, mesmo no modo Automático. Os comandos que ele roda não
têm limite de pasta: quem os controla é o modo de permissão.

## Como usar

### Atalhos

| Tecla | Ação |
|---|---|
| Enter | envia a mensagem |
| Shift+Enter | quebra linha |
| Ctrl+Enter | aprova a ação que estiver pendente, com o campo vazio |
| Ctrl+Enter | coloca a mensagem na fila, com o assistente trabalhando |
| Ctrl+V | cola o texto da área de transferência, ou uma imagem, como um print |
| 1 a 5 | escolhe uma opção do menu Modo, com ele aberto |
| P ou D | fixa ou apaga a conversa, com o menu dela aberto |
| Enter | abre o endereço digitado na barra do navegador |

### Conversas

Cada conversa da lista tem um botão "…". Ele abre um menu com duas opções:

- **Fixar:** leva a conversa para o topo da lista, com um alfinete ao lado. Fixar não conta
  como uso recente. No menu, a opção passa a ser "Desafixar".
- **Apagar:** abre a janela "Excluir conversa?", que espera a confirmação. Apagar remove a
  conversa deste computador; o que já foi enviado ao modelo não volta.

### Imagens

Depois de tirar um print (Win+Shift+S ou a tecla Print Screen), aperte Ctrl+V na caixa de
mensagem. A imagem vira um anexo, com a miniatura e o nome, e o assistente a vê junto com o
texto. Um clique na miniatura remove o anexo. Também dá para anexar arquivo PNG, JPG, GIF ou
WebP pelo botão + ou arrastando para a janela.

Um print colado com mais de 1568 pixels no lado maior é reduzido antes de ir, para gastar menos
tokens; arquivo anexado vai como está, até 4 MB. A imagem vai inteira para o serviço do modelo,
como qualquer mensagem, e fica guardada dentro da conversa, que cresce com cada imagem. Os
modelos da Z.ai enxergam imagem (conferido com o glm-5.4). Um modelo local só aceita se for dos
que enxergam; os pequenos em geral não.

### Auxiliares

Quando uma tarefa pede ler muita coisa, o assistente pode passar partes dela a auxiliares. Cada
um trabalha sozinho, sem ver a conversa, e devolve só a resposta. Assim a conversa não enche com
dezenas de arquivos ou páginas, e leituras independentes vão em paralelo.

O assistente decide quando usar. Para pedir, escreva algo como "use auxiliares para..." ou
"pesquise com três auxiliares". Na conversa, cada um aparece como uma linha compacta: o título da
tarefa, o que ele está lendo naquele momento e, no fim, quantas leituras fez e quanto demorou.
Clique na linha para ver a tarefa, o caminho dele e a resposta.

O que um auxiliar faz é de leitura apenas:

- lista pastas e lê arquivos, de qualquer lugar, com as mesmas regras de arquivo do assistente
- lê páginas da web por um pedido simples, com os links do resultado. O navegador embutido é um
  só e fica com o assistente
- não grava, não roda comandos, não clica em sites e não faz perguntas. Por isso nunca pede
  confirmação
- não lê arquivo de chaves e senhas. Se for preciso, o assistente lê, com a confirmação de sempre

Página feita com JavaScript pode voltar quase vazia por esse caminho. O auxiliar avisa, e o
assistente pode abrir a página no navegador embutido.

Limites: até três auxiliares ao mesmo tempo, até 12 por resposta e 25 rodadas de ferramenta para
cada um. Cada auxiliar é uma conversa inteira com o modelo, então gasta tokens como uma. Use para
leituras grandes, não para abrir um ou dois arquivos. Auxiliares usam o mesmo modelo do
assistente e só existem com o conjunto completo de ferramentas.

### Desfazer alterações

Cada arquivo que o assistente cria ou edita ganha uma linha na conversa, com um botão "Desfazer"
à direita. Ao abrir a linha, você vê o arquivo, quantas linhas entraram e saíram e a diferença
linha a linha: em verde o que entrou, em vermelho o que saiu.

Desfazer devolve o arquivo ao que era antes daquela alteração. Se o arquivo foi criado pelo
assistente, ele é apagado, junto com as pastas que a criação tinha feito. Várias edições no mesmo
arquivo se desfazem de trás para frente, uma linha de cada vez.

Só dá para desfazer se o arquivo ainda estiver como o assistente o deixou. Se ele mudou depois,
por você, por um comando ou por outra edição, o programa não desfaz, para não apagar o que veio
depois, e diz o motivo. Aí a linha passa a oferecer "Restaurar", que grava a versão anterior por
cima do que há agora. Enquanto o assistente está trabalhando, o botão não aparece.

Antes de cada gravação, o programa copia para `%APPDATA%\glm-desktop\changes\` as duas versões do
arquivo, a de antes e a de depois. As cópias de uma conversa saem quando a conversa é apagada. Se
as cópias passarem de 512 MB no total, as mais antigas saem na próxima vez que o programa abrir.

Arquivo alterado por um comando que o assistente rodou, como um script que reescreve arquivos,
não tem cópia. Para isso, só um controle de versão na pasta.

### Artefatos

Quando o resultado é um conteúdo feito para ser visto, e não só lido na conversa, o assistente
cria um artefato. Ele abre numa pré-visualização no painel da direita, no lugar do navegador. Há
três tipos:

- página HTML, com estilo e script dentro dela: um painel, uma calculadora, um jogo
- desenho ou diagrama em SVG
- documento longo em Markdown

O assistente decide quando usar. Para pedir, escreva algo como "mostre isso como um painel ao
lado". Na conversa, cada artefato é uma linha, "Criar o artefato" ou "Atualizar o artefato", com
um atalho "Ver" que abre a pré-visualização.

A barra da pré-visualização tem o título, as versões e dois botões. O assistente atualiza um
artefato chamando de novo com o mesmo id, e as setas voltam às versões anteriores. "Copiar" põe
o código na área de transferência. "Salvar" grava o conteúdo num arquivo `.html`, `.svg` ou
`.md`. O X fecha o painel. Com o painel mostrando um artefato, o botão do globo volta ao
navegador.

O que vale saber:

- o artefato fica dentro da conversa, no arquivo dela. Não é arquivo no computador; para isso o
  assistente usa a ferramenta de gravar arquivo
- página HTML roda com scripts. Ela não enxerga os logins do navegador embutido e não recebe
  permissões de câmera, localização ou notificações. Links de dentro dela abrem no navegador do
  computador
- uma página pode usar bibliotecas por endereço `https`. Sem internet, só o que está dentro
  dela funciona
- documento em Markdown é desenhado pelo próprio programa, com o visual da conversa
- artefato é conteúdo criado pela IA. Não digite senhas nem dados pessoais em uma página que ele
  gerou

### Limite de contexto

O contexto é o quanto o modelo consegue ler de cada vez. Faltando 15% dele, aparece um aviso
acima da caixa de mensagem, com o que resta e um atalho para começar uma conversa nova.
Faltando 5%, o aviso fica vermelho.

| Modelo | Contexto |
|---|---|
| glm-5.4 | 1.000.000 tokens |
| glm-5.1 | 200.000 tokens |
| glm-4.5-air | 128.000 tokens |

Para outro modelo, informe o limite em Configurações, em Contexto do modelo. Para modelos
locais, vale o campo `context` de cada um. O aplicativo não compacta conversas: no limite,
comece outra e leve um resumo.

Perto do limite, o teto de cada resposta diminui sozinho, para caber na janela do modelo.

### Respostas longas

Cada resposta tem um teto de tamanho, em Configurações, em "Limite de tamanho da resposta". O
padrão é 65.536 tokens, e o raciocínio do modelo conta junto. É só um teto: por ser alto, não
gasta mais. Se o serviço que você usa aceita menos, o programa abaixa até um valor que ele
aceite.

Quando uma resposta bate no teto, o assistente não para no meio da tarefa. O programa avisa o
modelo do que aconteceu e ele continua de onde parou, sem você pedir nada. O texto emenda na
mesma mensagem, e no fim aparece um aviso de que a resposta foi longa. Se isso se repetir,
aumente o limite. Depois de sete cortes seguidos sem chegar ao fim, ele para e diz.

Cada pedido pode usar até 100 rodadas de ferramenta. Passando disso, o assistente para e avisa:
é a trava contra repetição sem fim.

### Quando a conexão cai

Se a conexão cair no meio da resposta, ou se o servidor ficar dois minutos sem produzir nada,
o assistente pede a mesma resposta de novo, até três vezes. Nada tinha sido executado, então
repetir o pedido não repete nada. Enquanto espera, aparece "A resposta travou. Pedindo de novo
(2 de 3)…" acima da caixa de mensagem. Se a resposta não vier nem assim, ele avisa e você pode
mandar de novo. Os auxiliares fazem o mesmo.

Com um servidor no próprio computador, a espera é de dez minutos, porque carregar um modelo
pode demorar.

O botão de parar responde na hora, mesmo com o servidor em silêncio, e o que já tinha chegado
fica na conversa.

### Barra de status

Fica abaixo da caixa de mensagem, na ordem modelo, nível do raciocínio, modo e uso do plano.
Cada item abre um menu.

O nível do raciocínio controla quanto o modelo pensa antes de responder: Leve, Médio, Alto
(padrão) e Máx. Níveis altos demoram mais e consomem mais do plano. Ele só existe nos modelos
da Z.ai: com um modelo adicionado em uso (local ou de outro serviço), ele some da barra, e o
anel de uso do plano dá lugar a uma marca com a origem do modelo: Local ou o nome do serviço.

Enquanto o modelo pensa, o fim do raciocínio aparece chegando na conversa, para dar para ver
que ele está trabalhando. Quando ele começa a responder, a linha se fecha e passa a dizer
quanto pensou; um clique nela abre o raciocínio inteiro. Em tarefas grandes, com o nível Alto,
ele pode pensar alguns minutos antes de cada passo. Se preferir mais rápido, baixe o nível.

O menu Modelo tem três seções: Z.ai, Outras IAs e Neste computador.

O modo de permissão controla quanto o assistente decide sozinho:

| Modo | Comportamento |
|---|---|
| Automático (padrão) | grava arquivos da pasta de trabalho e clica em páginas sem perguntar. Pergunta antes de comandos que parecem destrutivos, antes de gravar fora da pasta de trabalho e antes de enviar formulários |
| Manual | pergunta antes de qualquer alteração |
| Aceitar edições | cria e edita arquivos da pasta de trabalho sem perguntar. Comandos, ações em sites e gravações fora da pasta ainda perguntam |
| Planejamento | primeiro lê e apresenta um plano, e só altera depois da aprovação |
| Ignorar permissões | nunca pergunta |

A detecção de comandos destrutivos no modo Automático usa uma lista de palavras-chave, não
uma análise do comando. "Ignorar permissões" só liga depois de uma confirmação. O modo vale
enquanto o programa estiver aberto e volta a Automático na próxima vez. Trocar de modo no meio
de uma resposta vale na hora para o que ainda não tinha rodado; um pedido que já está na tela
continua esperando a sua resposta.

Em qualquer modo, menos em Ignorar permissões, o assistente também pede confirmação para ler ou
gravar arquivos de chaves e senhas, como a pasta `.ssh` e o `config.json` deste programa. Ele
reconhece esses arquivos pelo nome do caminho. A ideia é não mandar uma chave ao modelo sem o
usuário ver; não é uma trava de segurança.

No pedido de confirmação, "Sempre nesta conversa" aprova a ferramenta até o fim da conversa,
inclusive para gravar fora da pasta de trabalho. Os arquivos de chaves e senhas voltam a
perguntar.

Em qualquer modo, o botão à direita da caixa de mensagem interrompe o que estiver rodando.

### Navegador

O botão do globo abre o navegador ao lado da conversa. Ele também abre sozinho quando o
assistente usa um site. A barra tem voltar, avançar, recarregar, o campo de endereço e um
botão para abrir a página no navegador do computador.

## Modelos locais

Além dos modelos GLM, o programa usa modelos que rodam no próprio computador. Eles não
consomem o plano da Z.ai e, depois de baixados, funcionam sem internet.

### O que precisa

Um servidor de modelos local. O programa acha sozinho estes, nos endereços padrão deles:

| Servidor | Endereço | Onde baixar |
|---|---|---|
| Ollama | `http://localhost:11434/v1` | https://ollama.com/download |
| LM Studio | `http://localhost:1234/v1` | https://lmstudio.ai |
| llama.cpp | `http://localhost:8080/v1` | https://github.com/ggml-org/llama.cpp |

Serve qualquer outro que entenda a API de chat da OpenAI. A velocidade depende da placa de
vídeo e da memória do computador.

### Adicionar um modelo

1. Abra o servidor e deixe pelo menos um modelo instalado nele.
2. No programa, clique em Modelo, na barra de status, e depois em "Adicionar modelo local…".
3. A janela mostra os modelos do servidor. Clique em Adicionar.
4. Escolha o modelo no mesmo menu Modelo, em "Neste computador".

Com o Ollama, a janela traz também uma lista de modelos pequenos prontos para baixar. Quando o
download termina, o modelo já fica adicionado e entra em uso, se não havia outro modelo local
em uso.

Para um servidor em outro endereço, digite o endereço e clique em Procurar modelos. Se o
servidor não listar os modelos, use "Adicionar à mão", com o nome exatamente como o servidor o
conhece.

### Ferramentas

Cada modelo local tem um nível de ferramentas, que você troca na janela Modelos locais:

| Nível | O que o modelo pode fazer |
|---|---|
| Sem ferramentas | só conversa |
| Arquivos | lê e cria arquivos, roda comandos e faz perguntas |
| Tudo | também usa o navegador embutido e as skills |

O padrão vem do tamanho do modelo: os pequenos começam em Arquivos. Modelos pequenos erram
chamadas de ferramenta com facilidade, ainda mais quando têm muitas opções. Se o modelo
descrever a ação em vez de executá-la, ou chamar uma ferramenta numa pergunta comum, diminua
o nível. Os modos de permissão valem para os modelos locais do mesmo jeito.

### Tamanho da conversa

No Ollama, cada modelo local vê 8192 tokens de cada vez, cerca de 25 mil caracteres. O
programa avisa quando a conversa chega perto disso. Para mudar o limite, edite o campo
`context` do modelo no `config.json`. Em outros servidores, o limite é o que está configurado
neles.

Modelos locais recebem um prompt mais curto e respostas mais determinísticas (temperatura
0,2) do que os da Z.ai, porque foi assim que erraram menos nos testes.

## Outras IAs

O programa também conversa com a IA de outro serviço, só com a chave dele. As mensagens vão
para esse serviço, na conta dele; o plano da Z.ai não entra.

| Serviço | Endereço que o programa usa |
|---|---|
| OpenAI | `https://api.openai.com/v1` |
| Claude | `https://api.anthropic.com` |
| Gemini | `https://generativelanguage.googleapis.com/v1beta/openai` |
| DeepSeek | `https://api.deepseek.com/v1` |
| Groq | `https://api.groq.com/openai/v1` |
| Mistral | `https://api.mistral.ai/v1` |
| OpenRouter | `https://openrouter.ai/api/v1` |
| xAI | `https://api.x.ai/v1` |

### Adicionar um modelo

1. Clique em Modelo, na barra de status, e depois em "Adicionar outra IA…".
2. Escolha o serviço e cole a chave dele. A chave fica escondida; o ícone do olho a mostra.
3. Clique em "Ver modelos". A janela lista o que o serviço tem para esta chave.
4. Clique em Adicionar ao lado de um modelo.
5. Escolha o modelo no menu Modelo, em "Outras IAs".

O primeiro modelo adicionado entra em uso na hora. Os outros você escolhe no menu.

Para um serviço que não está na lista, use "Outro…": digite o endereço dele e informe se a API
é a da OpenAI ou a da Anthropic. Se o serviço não listar os modelos, use "Adicionar à mão",
com o nome exatamente como o serviço o conhece.

### O que muda

- Modelos de outros serviços recebem todas as ferramentas e o prompt completo. O nível de
  ferramentas dá para trocar na janela Outras IAs.
- O limite de contexto começa com o valor do serviço, que é uma aproximação. Para ajustar,
  edite o campo `context` do modelo no `config.json`.
- A chave de cada serviço fica em texto puro no `config.json`, como a da Z.ai.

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
| `%APPDATA%\glm-desktop\config.json` | chave da API da Z.ai, chaves dos outros serviços, endereço, modelo, nível do raciocínio, pasta de trabalho, modelos adicionados e o que está em uso |
| `%APPDATA%\glm-desktop\conversations\` | uma conversa por arquivo JSON |
| `%APPDATA%\glm-desktop\changes\` | cópias dos arquivos que o assistente criou ou alterou, para mostrar a diferença e desfazer |
| `%APPDATA%\glm-desktop\skills\` | skills do usuário |
| `%APPDATA%\glm-desktop\browser\` | logins e cookies dos sites visitados |
| `%USERPROFILE%\.ollama\models\` | os modelos baixados pelo Ollama |

As chaves ficam em texto puro no `config.json`. Não compartilhe esse arquivo. As cópias em
`changes\` têm o conteúdo dos arquivos alterados: se o assistente editar um arquivo de senhas, uma
cópia fica lá até a conversa ser apagada. Os artefatos também ficam no arquivo da conversa, com
o conteúdo inteiro.

As mensagens, o conteúdo dos arquivos lidos e o texto das páginas visitadas vão para quem
executa o modelo: a Z.ai, por padrão. Com um modelo local, elas ficam no computador e vão só
para o servidor local. Com um modelo de outro serviço, vão para esse serviço.

## Estrutura do projeto

```
src/
  main.rs       abre a janela
  agent.rs      loop do agente: chama o modelo, roda as ferramentas, repete
  api.rs        cliente da API Messages (Z.ai, Claude) com streaming
  openai.rs     cliente da API de chat da OpenAI: servidores locais e outros serviços
  ollama.rs     API própria do Ollama
  providers.rs  outros serviços de IA e as listas de modelos deles
  context.rs    aviso de limite de contexto
  sse.rs        leitor do formato de streaming
  browser.rs    comandos do navegador e os scripts que agem na página
  tools.rs      ferramentas de arquivo, comando e navegador
  artifacts.rs  artefatos: o que o assistente cria para a pré-visualização
  changes.rs    cópia dos arquivos alterados, para ver a diferença e desfazer
  helper.rs     auxiliares a quem o assistente passa tarefas de leitura
  fetch.rs      leitura de páginas da web sem o navegador embutido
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
    artifact_bar.rs lista de artefatos e barra da pré-visualização
    preview.rs      pré-visualização dos artefatos (WebView2)
    bottom_bar.rs   barra de status e menus
    local_models.rs janela de modelos locais
    other_models.rs janela de outras IAs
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
thread da interface e espera a resposta. Cada auxiliar é uma thread do lado do agente, com a
própria conversa com o modelo: o assistente só recebe a resposta dele.

## Testes

```
cargo test                                        # testes rápidos, sem rede
cargo test -- --ignored --nocapture --test-threads=1   # testes contra os serviços de verdade
```

Os testes contra a Z.ai leem a chave do `config.json`, trabalham numa pasta temporária e
gastam cota do plano. Rode-os um de cada vez: em paralelo, a Z.ai recusa com limite de
requisições. A delegação a auxiliares tem teste sem rede, em que um servidor de mentira faz o
papel do modelo. Os dos modelos locais rodam quando há um Ollama aberto com algum modelo
instalado; `GLM_DESKTOP_LOCAL_MODEL` escolhe o modelo e `GLM_DESKTOP_LOCAL_URL` aponta para
outro servidor. Um último teste chama os oito serviços de outras IAs com uma chave que não
existe, para conferir que cada um recusa e o programa avisa; não gasta nada.

## Limitações

- só roda no Windows
- o navegador tem uma aba só e trabalha com o texto da página, sem ver imagens
- páginas não recebem permissões de câmera, localização ou notificações
- não tem ferramenta própria para criar arquivos Word, Excel ou PowerPoint
- não tem conector MCP
- artefato aceita HTML, SVG e Markdown. Não roda React nem outros componentes
- o programa não baixa nem roda modelos por conta própria: precisa de um servidor local
- não compacta conversas longas. Perto do limite do modelo, só avisa
- desfazer cobre só o que o assistente grava com as ferramentas de arquivo. O que um comando roda
  por ele mudar não tem cópia
- modelos locais pequenos erram bastante. Só o Ollama com os modelos Qwen 2.5 de 0,5B e 1,5B
  foi testado
- dos outros serviços de IA, só foi conferido o endereço e a recusa de chave inválida. Não
  houve conversa de verdade com eles
- a interface quase não tem teste automático: só o hover e o clique dos itens de menu, dos botões de texto, da lista de conversas, das linhas de auxiliares, do botão de desfazer e do atalho de artefatos
