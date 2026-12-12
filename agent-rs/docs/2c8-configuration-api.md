# 2c8 API: konfiguration

Underlag: 2c8:s OpenAPI-spec från testservern (`GET /api/v1/openapi.json`, hämtad 2026-12-12; "MT backend REST API documentation", `info.version` 1.0.0, **2c8-build `x-2c8-build.version` 2026.1-u4**, commit `131780f5…`, 128 sökvägar) och modelM8:s kod (worktree `ims-take-3`). Endpointen är inte anropad mot en riktig server, så exemplet längst ned är konstruerat och inte ett verkligt svar.

## Endpoints

| Endpoint | operationId | Vad den ger |
|---|---|---|
| `GET /api/v1/repositories/{repositoryId}/configuration` | `getRepositoryConfiguration` | Konfigurationen för ett repository |
| `GET /api/v1/configuration-templates` | `getConfigurationTemplates` | Lista med konfigurationsmallar på servern, inte kopplade till ett repository |
| `GET /api/v1/configuration-templates/{configurationTemplateId}` | `getConfigurationTemplate` | En mall |

Alla tre ger samma konfigurationsobjekt. För mallarna ligger det under fältet `config`.

## Parametrar

### Repository-konfigurationen

| Parameter | Var | Obligatorisk | Anmärkning |
|---|---|---|---|
| `repositoryId` | path | ja | UUID |

Inga frågeparametrar.

### Mall-listan

| Parameter | Standard |
|---|---|
| `fields` | – |
| `projection` | `DEFAULT` |
| `startAt` | `0` |
| `maxResults` | `10` |
| `sortBy` | – |
| `ascending` | `true` |
| `filter` | tom |
| `filterFields` | – |

### En enskild mall

| Parameter | Var | Obligatorisk | Standard |
|---|---|---|---|
| `configurationTemplateId` | path | ja | – |
| `fields` | query | nej | – |
| `projection` | query | nej | `DEFAULT` |

### Felkoder

400, 401, 403, 404 (inte för mall-listan), 500 samt 429 med `retryAfterSeconds`.

## Svarets form

### Repository-konfigurationen

`RepositoryConfiguration` är samma typ som mallens `config` (`MtbConfigurationTemplateDataDto`).

### Mall-listan

`ConfigurationTemplatePage`:

| Fält | Typ |
|---|---|
| `startAt` | heltal |
| `maxResults` | heltal |
| `total` | heltal |
| `data` | lista av `ConfigurationTemplateView` |

### Mall

`ConfigurationTemplateView`:

| Fält | Typ |
|---|---|
| `id` | heltal |
| `uuid` | sträng |
| `title` | sträng |
| `config` | konfigurationsobjektet |

## Konfigurationsobjektets fält

| Grupp | Fält |
|---|---|
| Identitet | `name`, `version`, `uuid` |
| Brytare (`"on"` eller `"off"`) | `permissions`, `language`, `revisions`, `layers`, `lists`, `alternativeid`, `forcealtidonmodels`, `forcealtidonsymbols`, `editlockedrevisions`, `centerrelations`, `documentresponsible`, `forcegrid`, `breakdownsymbols`, `copybreakdownattributes` |
| Tillåtna typer | `modeltypes` (`modeltype[]`, `inclusive`), `objecttypes` (lista med `modelType`, `objecttype[]`, `inclusive`), `relationtypes` (`relationtype[]`, `inclusive`) |
| Rekommenderade relationer | `relationrecommendations` (`from[]` med `objecttype` och `to[]`; varje `to` har `objectType`, `relation[]`, `norelation`, `default`; samt `forced`) |
| Simbanor | `swimlanes` (`editable`, `swimlane[]` med `objectType` och `swimlaneRelation[]` av `objectType` och `relationType`) |
| Snabbritning | `quickdraw` (`enabled`, `override[]`, `default`, `distance-to-new-symbol` med `top`, `left`, `bottom`, `right`; knappar per sida med `edgeType`, `outputType`, `reverse`) |
| Mönster | `pattern` (`top`, `left`, `bottom`, `right`) |
| Storlekar och rutnät | `symbolsizes` (`symbol[]` med `type`, `width`, `height`, `canchange`), `framesizes` (`framesize[]` med `name`, `width`, `height`), `gridsize` |
| Utseende | `colorprofiles` (`createable`, `editable`, `changeable`), `fontediting` (`descriptions`, `documents`, `labels` med `size`, `editable`, `defaultfont`), `paperlayouts` |
| Alternativa symboler | `defaultaltsymbols`, `disabledaltsymbols` |
| Export | `exportdata` |

## Konstruerat exempel

```json
{
  "name": "Lättkrängt IMS",
  "version": "1.0",
  "uuid": "…",
  "permissions": "on",
  "revisions": "on",
  "layers": "off",
  "modeltypes": { "inclusive": true, "modeltype": ["process", "organisation"] },
  "objecttypes": [
    { "modelType": "process", "inclusive": true, "objecttype": ["activity", "role", "businessObject"] }
  ],
  "symbolsizes": {
    "symbol": [{ "type": "activity", "width": 75, "height": 50, "canchange": true }]
  },
  "quickdraw": {
    "enabled": true,
    "distance-to-new-symbol": { "top": 60, "left": 100, "bottom": 60, "right": 100 }
  }
}
```

## Hur modelM8 använder den

- Repository-konfigurationen har ingen egen modelM8-verktygsfunktion. Den hämtas internt (`loadRepoConfiguration` i `src/methodology/rules-engine.ts`) av `get_methodology`, `list_allowed_types`, `validate_against_methodology`, granskningen (`process-reader.ts`) och skrivningen (`process-writer.ts`), för att kontrollera tillåtna typer och namn. Om hämtningen misslyckas returneras `null` och arbetet fortsätter utan konfigurationen.
- Symbolstorlekar läses ur `symbolsizes.symbol[]`. Saknas en typ används fasta standardstorlekar, till exempel 75×50 för aktivitet, 90×50 för process och 18×18 för affärsobjekt.
- Avstånd till ny symbol läses ur `quickdraw["distance-to-new-symbol"]`.
- Mallarna nås genom verktygen `list_configuration_templates` och `get_configuration_template`.

## Att bygga vidare på

- Ett verkligt svar från ett riktigt repository (struktur med värden).
- Vilka fält som styr vad som är tillåtet att modellera i IMS.
- Skillnader mellan repository-konfigurationen och mallen den skapades från.
