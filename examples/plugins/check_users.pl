#!/usr/bin/env perl
# PLUGIN_NAME=LOGGED_IN_USERS
#
# Example plugin: number of logged in users (warning at 5, critical at 10).
use strict;
use warnings;

my @users = grep { /\S/ } `who`;
my $count = scalar @users;
my ($warn, $crit) = (5, 10);
my $state = $count >= $crit ? 2 : $count >= $warn ? 1 : 0;
print "$count users logged in | users=$count;$warn;$crit\n";
print $_ for @users;
exit $state;
