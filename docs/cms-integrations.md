# CMS Integrations Guide (Payload CMS, Sanity CMS, Webhooks, WordPress, Markdown)

OutWriter supports two ways to publish articles, featured `2400x1260` covers, and inline `1600x900` diagrams into **Payload CMS** and **Sanity CMS**:

1. **Direct Native API Integration (Recommended)**: OutWriter uploads your local `.webp` cover and inline diagrams directly to Payload's Media collection or Sanity's Assets CDN, rewrites all `./assets/*.webp` links inside `contentMarkdown` and `contentHtml` to the hosted CMS URLs, and creates or updates the post by `slug`. You do not need to configure S3/R2 or deploy custom webhook code.
2. **Outrank-Compatible Bearer Webhook (`POST /api/outrank`)**: If your site already exposes an Outrank webhook route, OutWriter delivers wire-compatible JSON signed with `Authorization: Bearer <token>` and `X-Outrank-Signature: sha256=<hmac>`.

---

## 1. Payload CMS (v2 and v3)

### Option A: Direct Payload REST + Media Upload (Zero Code Required)

1. In Payload CMS, enable API Key authentication on your `users` collection (or generate a service user JWT):
   ```ts
   // collections/Users.ts
   export const Users: CollectionConfig = {
     slug: "users",
     auth: {
       useAPIKey: true,
     },
     fields: [],
   };
   ```
   Create a dedicated user in Payload Admin, check **Enable API Key**, and copy the generated key.
2. Make sure your posts collection (for example `posts` or `blogs`) accepts these fields (or adapt via a `beforeChange` hook):
   - `title` (`text`)
   - `slug` (`text`, indexed/unique)
   - `metaDescription` or `excerpt` (`textarea`)
   - `featuredImage` (`upload`, relationTo `"media"`)
   - `contentMarkdown` (`textarea` or `code`) and/or `contentHtml` (`textarea`)
   - `tags` (`json` or array; if your Payload collection uses `[{ tag: string }]` array rows, normalize `string[]` in a 3-line `beforeValidate` hook)
   - `_status` (`"published"` or `"draft"`)
3. In OutWriter, open **Integrations & Doctor -> Add CMS Publisher**:
   - **Publisher Kind**: `Payload CMS (Direct REST + Media)`
   - **Payload CMS Site Base URL**: `https://www.yourdomain.com`
   - **Posts Collection Slug**: `blogs` (or `posts`)
   - **Media Collection Slug**: `media`
   - **Auth Header Scheme**: `Payload Users API Key` (sends `Authorization: users API-Key <KEY>`)
   - **Payload API Key / Bearer Token**: paste your Payload API key (encrypted in local Vault)

Or configure via CLI:

```bash
outwriter integrations upsert \
  --product-id <PRODUCT_ID> \
  --name "Payload Production" \
  --kind payload \
  --config-json '{"site_url":"https://www.yourdomain.com","collection_slug":"blogs","media_collection_slug":"media","auth_scheme":"api_key","auth_collection":"users","post_status":"published"}' \
  --secret "<PAYLOAD_USER_API_KEY>" \
  --default
```

When you click **Publish Article** (or when the daily background scheduler runs):
1. OutWriter uploads the cover `.webp` and every inline `./assets/*.webp` diagram to `POST https://www.yourdomain.com/api/media`.
2. OutWriter rewrites `./assets/...` in `contentMarkdown` and `contentHtml` to the returned `/api/media/file/...` URLs.
3. OutWriter queries `GET /api/blogs?where[slug][equals]=<slug>&limit=1` and either `POST`s a new post or `PATCH`es the existing post.

---

## 2. Sanity CMS

### Option A: Direct Sanity HTTP API + Assets CDN (Zero Code Required)

1. Open [sanity.io/manage](https://www.sanity.io/manage), select your project, go to **API -> Tokens**, and create an **Editor** token with write + asset upload permissions.
2. Note your **Project ID** (for example `abc123xy`), **Dataset** (usually `production`), and **Document Type** (`post` or `article`).
3. In OutWriter, open **Integrations & Doctor -> Add CMS Publisher**:
   - **Publisher Kind**: `Sanity CMS (Direct API + CDN Assets)`
   - **Sanity Project ID**: `abc123xy`
   - **Dataset**: `production`
   - **Document Type (`_type`)**: `post`
   - **Public Blog URL Prefix**: `https://yourdomain.com/blog`
   - **Sanity API Write Token**: paste your Sanity write token (encrypted in local Vault)

Or configure via CLI:

```bash
outwriter integrations upsert \
  --product-id <PRODUCT_ID> \
  --name "Sanity Production" \
  --kind sanity \
  --config-json '{"project_id":"abc123xy","dataset":"production","api_version":"2024-01-01","document_type":"post","publish_immediately":true,"site_blog_url_prefix":"https://yourdomain.com/blog"}' \
  --secret "<SANITY_WRITE_TOKEN>" \
  --default
```

What OutWriter writes on each Sanity publish:
- Uploads the cover `.webp` and all inline diagrams to `POST https://<project_id>.api.sanity.io/v2024-01-01/assets/images/<dataset>`.
- Converts Markdown + uploaded inline diagrams into **Portable Text** JSON blocks in `body` (referencing uploaded Sanity asset `_id`s), with headings, formatting marks, links, lists, blockquotes, code blocks, and tables.
- Upserts `_id: "outwriter-<slug>"` (or `"drafts.outwriter-<slug>"` if `publish_immediately` is `false`) via `createOrReplace` with:
  ```json
  {
    "_id": "outwriter-your-slug",
    "_type": "post",
    "title": "Article Title",
    "slug": { "_type": "slug", "current": "your-slug" },
    "excerpt": "120-160 char meta description",
    "mainImage": {
      "_type": "image",
      "alt": "Descriptive alt text",
      "asset": { "_type": "reference", "_ref": "image-..." }
    },
    "body": [
      {
        "_key": "b0001",
        "_type": "block",
        "style": "h2",
        "markDefs": [],
        "children": [{ "_key": "s0002", "_type": "span", "text": "Section Title", "marks": [] }]
      }
    ],
    "publishedAt": "2026-12-29T07:00:00.000Z"
  }
  ```

Optional `SanityConfig` schema-mapping fields:
- `body_field` (default `"body"`): target field name for the article body.
- `body_format` (default `"portable_text"`): `"portable_text"`, `"markdown"`, or `"html"`.
- `image_block_type` (default `"image"`): `_type` used for `mainImage` and inline Portable Text image blocks (e.g. `"figure"`).
- `code_block_type` (default `null`): optional custom block `_type` for fenced code blocks (e.g. `"code"` or `"codeBlock"`). When unset, code blocks emit standard Portable Text blocks with `"code"` marks.
- `table_block_type` (default `null`): optional custom block `_type` for GFM tables (e.g. `"table"`). When unset, tables emit standard Portable Text bullet blocks.
- `include_raw_content_fields` (default `false`): when `true`, also writes `metaDescription`, `contentMarkdown`, `contentHtml`, `tags`, and `imageUrl` for legacy custom schemas.

---

## 3. Outrank-Compatible Bearer Webhook (`POST /api/outrank`)

Use this option if your Next.js app already has a custom `/api/outrank` route (for example converting Markdown into Sanity Portable Text blocks or Payload Lexical AST nodes on your server).

1. Configure an **S3 or Cloudflare R2 bucket** in **Articles & Settings -> Asset Storage & Workspace Sync** so generated covers and inline diagrams have public `https://` URLs before webhook dispatch.
2. Add an **Outrank Bearer Webhook** integration pointing to `https://yourdomain.com/api/outrank` with your shared Bearer token.
3. Click **Send Test Delivery** in **Integrations & Doctor** to verify `HTTP 200` delivery.

### Webhook Payload Shape

- **Create (`publish_articles`)**:
  ```json
  {
    "event_type": "publish_articles",
    "timestamp": "2026-12-29T07:00:00.000Z",
    "data": {
      "articles": [
        {
          "id": "01940c7a-...",
          "title": "Article Title",
          "content_markdown": "## ...",
          "content_html": "<h2>...</h2>",
          "meta_description": "...",
          "created_at": "2026-12-29T07:00:00.000Z",
          "image_url": "https://cdn.yourdomain.com/blog/your-slug-cover.webp",
          "slug": "your-slug",
          "tags": ["tag-1", "tag-2"]
        }
      ]
    }
  }
  ```
- **Update (`update_article`)**:
  Same article object under `{ "event_type": "update_article", "timestamp": "...", "data": { "article": { ... } } }`.
- Headers sent on every request:
  - `Authorization: Bearer <YOUR_SECRET>`
  - `X-Outrank-Signature: sha256=<HMAC_SHA256_OF_RAW_BODY>`

---

## 4. WordPress REST API & Local Markdown

- **WordPress (`wordpress`)**: Provide your site URL, WordPress username, and an Application Password (`Users -> Profile -> Application Passwords`). OutWriter uploads the featured cover to `/wp-json/wp/v2/media` and publishes HTML to `/wp-json/wp/v2/posts`.
- **Local Markdown (`local_markdown`)**: Provide any local directory path. OutWriter writes `<slug>.md` with YAML frontmatter and copies the cover and inline `.webp` diagrams into `<output_dir>/images/`.
