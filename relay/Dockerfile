FROM node:24-alpine
WORKDIR /relay
COPY package.json package-lock.json ./
RUN npm ci --omit=dev --ignore-scripts --no-audit --no-fund
COPY server.mjs rooms.mjs files.mjs ordered.mjs ./
ENV HOST=0.0.0.0
USER node
EXPOSE 18766/tcp 18767/tcp 18768/udp
CMD ["node", "server.mjs"]
