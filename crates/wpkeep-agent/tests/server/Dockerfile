# The official image lacks the library that WordPress needs for its database.
ARG PHP
FROM php:${PHP}-fpm
RUN docker-php-ext-install mysqli >/dev/null
