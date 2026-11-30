FROM node:22-alpine AS build
WORKDIR /src
RUN corepack enable
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml ./
COPY apps/web/package.json apps/web/package.json
RUN pnpm install --frozen-lockfile
COPY apps/web apps/web
RUN pnpm --filter @rustchat/web build

FROM caddy:2-alpine
COPY deployment/Caddyfile /etc/caddy/Caddyfile
COPY --chmod=755 deployment/caddy-entrypoint.sh /usr/local/bin/rustchat-caddy-entrypoint
COPY --from=build /src/apps/web/dist /srv
EXPOSE 80 443
ENTRYPOINT ["/usr/local/bin/rustchat-caddy-entrypoint"]
CMD ["caddy", "run", "--config", "/etc/caddy/Caddyfile", "--adapter", "caddyfile"]
