# The official image lacks the library that WordPress needs for its database.
ARG PHP
FROM php:${PHP}-fpm
RUN docker-php-ext-install mysqli >/dev/null
# As many hosts have it: PHP keeps code in memory and never looks at the file
# again. PHP 8.5 always has this library.
RUN { php -m | grep -q OPcache || docker-php-ext-enable opcache; } \
  && printf 'opcache.enable=1\nopcache.validate_timestamps=0\n' >"$PHP_INI_DIR/conf.d/wpkeep.ini"
