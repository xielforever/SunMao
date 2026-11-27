FROM node:22-alpine AS build
WORKDIR /src
COPY package.json build.js ./
RUN npm run build

FROM nginx:1.27-alpine
COPY --from=build /src/dist /usr/share/nginx/html
EXPOSE 80
